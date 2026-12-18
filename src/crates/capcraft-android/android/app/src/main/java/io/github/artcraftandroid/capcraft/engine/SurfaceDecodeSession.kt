package io.github.artcraftandroid.capcraft.engine

import android.graphics.ImageFormat
import android.hardware.HardwareBuffer
import android.media.Image
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import io.github.artcraftandroid.capcraft.NativeContext
import java.io.Closeable
import java.util.ArrayDeque
import java.util.LinkedHashMap
import java.util.concurrent.Callable
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/**
 * Owns the ImageReader Surface and the native MediaCodec Surface decoder.
 *
 * All native handle operations run on one private executor. ImageReader
 * callbacks run on a separate HandlerThread, acquireNextImage() is used
 * (never FIFO pairing), and each Image is matched by its producer timestamp.
 * A lease keeps the Image/HardwareBuffer alive until the caller's GPU work
 * has completed and closes the lease.
 *
 * Seek replaces the reader and decoder together. This gives callbacks from
 * the previous Surface a distinct epoch, so a late callback can never be
 * mistaken for a frame in the new decoder generation.
 *
 * This is an opt-in prototype API; the existing CPU preview path is untouched.
 */
class SurfaceDecodeSession(
    private val path: String,
    private val width: Int,
    private val height: Int,
    private val maxImages: Int = 4,
) : Closeable {
    private data class ImageKey(val epoch: Long, val timestampNs: Long)

    class HardwareBufferLease internal constructor(
        private val nativeHandle: Long,
    ) : Closeable {
        private val released = AtomicBoolean(false)

        /** The native AHardwareBuffer reference is independent of its Image. */
        override fun close() {
            if (released.compareAndSet(false, true)) {
                NativeContext.surfaceHardwareBufferRelease(nativeHandle)
            }
        }
    }

    class FrameLease internal constructor(
        val image: Image,
        /** Monotonic ImageReader/decoder session generation. */
        val generation: Long,
        /** Generation reported by the current native SurfaceDecoder instance. */
        val decoderGeneration: Long,
        val editorTimestampNumerator: Long,
        val editorTimestampDenominator: Long,
        val surfaceTimestampNs: Long,
        private val release: () -> Unit,
    ) : Closeable {
        private val leaseLock = Any()
        private var released = false

        /**
         * Takes an independent native AHardwareBuffer reference. The returned
         * lease must be closed after Vulkan has finished using the allocation;
         * closing this frame lease will not invalidate that native reference.
         */
        fun acquireHardwareBuffer(): HardwareBufferLease = synchronized(leaseLock) {
            check(!released) { "The frame lease is already closed." }
            val buffer = image.hardwareBuffer
                ?: throw IllegalStateException("The Image has no HardwareBuffer.")
            val handle = NativeContext.surfaceHardwareBufferAcquire(buffer)
            check(handle != 0L) { "The native AHardwareBuffer reference could not be acquired." }
            HardwareBufferLease(handle)
        }

        /** The caller must close this lease only after GPU use has completed. */
        override fun close() {
            val shouldRelease = synchronized(leaseLock) {
                if (released) {
                    false
                } else {
                    released = true
                    true
                }
            }
            if (shouldRelease) {
                try {
                    image.close()
                } finally {
                    release()
                }
            }
        }
    }

    private val pathUtf8 = path.toByteArray(Charsets.UTF_8)
    private val decoderExecutor = Executors.newSingleThreadExecutor { task ->
        Thread(task, "aurora-surface-decoder")
    }
    private val callbackThread = HandlerThread("aurora-image-reader").apply { start() }
    private val callbackHandler = Handler(callbackThread.looper)
    private val lock = ReentrantLock()
    private val imagesChanged = lock.newCondition()
    private val queued = LinkedHashMap<ImageKey, ArrayDeque<Image>>()

    @Volatile
    private var closed = false

    /** Protected by lock. */
    private var activeEpoch = 0L
    /** Protected by lock. */
    private var queuedCount = 0
    /** Protected by lock. */
    private var outstandingLeases = 0

    private var reader: ImageReader
    /** Opaque pointer; touched only on decoderExecutor. */
    private var nativeHandle: Long
    /** Native decoder generation expected for the active Surface session. */
    private var expectedDecoderGeneration = 0L

    init {
        require(path.isNotBlank()) { "A media path is required." }
        require(width > 0 && height > 0) { "ImageReader dimensions must be positive." }
        require(maxImages in 3..8) { "maxImages must be between 3 and 8." }

        reader = createReader(epoch = 0)
        nativeHandle = try {
            onDecoderThread { NativeContext.surfaceOpen(pathUtf8, reader.surface) }
        } catch (error: Exception) {
            reader.close()
            callbackThread.quitSafely()
            decoderExecutor.shutdown()
            throw error
        }
        if (nativeHandle == 0L) {
            reader.close()
            callbackThread.quitSafely()
            decoderExecutor.shutdown()
            throw IllegalStateException("The native Surface decoder could not be opened.")
        }
    }

    /**
     * Decodes one Surface output and returns its exact matching Image.
     * Returns null at end of stream. Missing PTS, timeout, or stale output
     * fails closed; callback arrival order is never used as a substitute.
     */
    fun nextFrame(timeoutMs: Long = 2_000): FrameLease? = onDecoderThread {
        check(!closed) { "Surface decoder is closed." }
        require(timeoutMs > 0) { "timeoutMs must be positive." }

        val epoch = lock.withLock {
            check(outstandingLeases < maxImages - 2) {
                "Close an existing frame lease before acquiring another Image."
            }
            activeEpoch
        }

        val values = NativeContext.surfaceNext(nativeHandle)
            ?: throw IllegalStateException("The native Surface decoder returned no frame metadata.")
        if (values.isEmpty()) {
            throw IllegalStateException("The native Surface decoder returned an empty result.")
        }
        when (values[0]) {
            0L -> return@onDecoderThread null
            -1L -> throw IllegalStateException("The native Surface decoder failed.")
            1L -> Unit
            else -> throw IllegalStateException("The native Surface decoder returned an unknown status.")
        }
        check(values.size == 6) { "Invalid native Surface frame metadata." }

        val decoderGeneration = values[1]
        check(decoderGeneration == expectedDecoderGeneration) {
            "Stale native decoder generation: expected $expectedDecoderGeneration, got $decoderGeneration."
        }
        val editorNum = values[2]
        val editorDen = values[3]
        val surfaceNum = values[4]
        val surfaceDen = values[5]
        check(surfaceDen > 0) {
            // A frame without PTS cannot be correlated safely with Image.timestamp.
            discardQueuedImages(epoch)
            "The decoded Surface frame has no presentation timestamp."
        }
        val timestampNs = surfaceTimestampNs(surfaceNum, surfaceDen)
        val image = awaitImage(ImageKey(epoch, timestampNs), timeoutMs)

        FrameLease(
            image = image,
            generation = epoch,
            decoderGeneration = decoderGeneration,
            editorTimestampNumerator = editorNum,
            editorTimestampDenominator = editorDen,
            surfaceTimestampNs = timestampNs,
        ) {
            lock.withLock {
                outstandingLeases = (outstandingLeases - 1).coerceAtLeast(0)
                imagesChanged.signalAll()
            }
        }
    }

    /**
     * Starts a fresh Surface generation at editor-relative microseconds.
     * Replacing ImageReader as well as MediaCodec prevents a late callback
     * from the previous Surface being tagged as a frame from the new seek.
     * All outstanding FrameLeases must be closed before seeking.
     */
    fun seek(positionUs: Long) = onDecoderThread {
        check(!closed) { "Surface decoder is closed." }
        lock.withLock {
            check(outstandingLeases == 0) {
                "Close all frame leases before seeking."
            }
        }
        val nextEpoch = Math.addExact(lock.withLock { activeEpoch }, 1L)
        val replacement = createReader(nextEpoch)

        NativeContext.surfaceClose(nativeHandle)
        nativeHandle = 0L
        reader.close()
        lock.withLock {
            activeEpoch = nextEpoch
            clearQueuedLocked()
        }

        val replacementHandle = NativeContext.surfaceOpen(pathUtf8, replacement.surface)
        if (replacementHandle == 0L) {
            replacement.close()
            closed = true
            throw IllegalStateException("The native Surface decoder could not reopen after seek.")
        }
        if (!NativeContext.surfaceSeek(replacementHandle, positionUs)) {
            NativeContext.surfaceClose(replacementHandle)
            replacement.close()
            closed = true
            throw IllegalStateException("The native Surface decoder could not seek.")
        }

        reader = replacement
        nativeHandle = replacementHandle
        // A newly opened native decoder starts at generation 0; the seek
        // above advances it once before any frame can be emitted.
        expectedDecoderGeneration = 1L
    }

    private fun createReader(epoch: Long): ImageReader {
        val created = ImageReader.newInstance(
            width,
            height,
            ImageFormat.PRIVATE,
            maxImages,
            HardwareBuffer.USAGE_GPU_SAMPLED_IMAGE,
        )
        created.setOnImageAvailableListener({ source ->
            while (true) {
                val image = try {
                    source.acquireNextImage()
                } catch (error: IllegalStateException) {
                    Log.w(TAG, "ImageReader acquisition reached its bounded image limit.")
                    null
                } ?: break

                lock.withLock {
                    if (closed || epoch != activeEpoch) {
                        image.close()
                    } else {
                        // Keep a bounded timestamp queue while leaving at least
                        // one ImageReader slot available for the next callback.
                        val capacity = (maxImages - outstandingLeases - 2).coerceAtLeast(1)
                        while (queuedCount >= capacity) {
                            dropOldestLocked()
                        }
                        val key = ImageKey(epoch, image.timestamp)
                        queued.getOrPut(key) { ArrayDeque() }.addLast(image)
                        queuedCount++
                        imagesChanged.signalAll()
                    }
                }
            }
        }, callbackHandler)
        return created
    }

    private fun awaitImage(key: ImageKey, timeoutMs: Long): Image {
        var remainingNanos = TimeUnit.MILLISECONDS.toNanos(timeoutMs)
        lock.lock()
        try {
            while (true) {
                val queue = queued[key]
                val image = queue?.pollFirst()
                if (image != null) {
                    queuedCount--
                    if (queue.isEmpty()) queued.remove(key)
                    outstandingLeases++
                    return image
                }
                check(!closed && key.epoch == activeEpoch) {
                    "The ImageReader generation changed while waiting for a frame."
                }
                if (remainingNanos <= 0) {
                    throw TimeoutException("No ImageReader Image matched the decoded PTS.")
                }
                remainingNanos = imagesChanged.awaitNanos(remainingNanos)
            }
        } finally {
            lock.unlock()
        }
    }

    private fun discardQueuedImages(epoch: Long) {
        lock.withLock {
            val iterator = queued.entries.iterator()
            while (iterator.hasNext()) {
                val entry = iterator.next()
                if (entry.key.epoch == epoch) {
                    entry.value.forEach(Image::close)
                    queuedCount -= entry.value.size
                    iterator.remove()
                }
            }
        }
    }

    private fun dropOldestLocked() {
        val iterator = queued.entries.iterator()
        if (!iterator.hasNext()) return
        val entry = iterator.next()
        val image = entry.value.pollFirst()
        if (image != null) {
            queuedCount--
            image.close()
        }
        if (entry.value.isEmpty()) iterator.remove()
    }

    private fun clearQueuedLocked() {
        queued.values.forEach { queue -> queue.forEach(Image::close) }
        queued.clear()
        queuedCount = 0
        imagesChanged.signalAll()
    }

    private fun <T> onDecoderThread(block: () -> T): T {
        try {
            return decoderExecutor.submit(Callable(block)).get()
        } catch (error: ExecutionException) {
            throw (error.cause ?: error)
        }
    }

    override fun close() {
        if (decoderExecutor.isShutdown) return
        onDecoderThread {
            if (!closed) {
                lock.withLock {
                    check(outstandingLeases == 0) {
                        "Close all frame leases before closing the Surface decoder."
                    }
                    closed = true
                    activeEpoch = Math.addExact(activeEpoch, 1L)
                    clearQueuedLocked()
                }
                NativeContext.surfaceClose(nativeHandle)
                nativeHandle = 0L
                reader.close()
            }
        }
        decoderExecutor.shutdown()
        callbackThread.quitSafely()
    }


    private companion object {
        const val TAG = "AuroraSurface"
    }
}
