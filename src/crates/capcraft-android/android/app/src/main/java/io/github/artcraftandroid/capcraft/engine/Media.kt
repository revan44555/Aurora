package io.github.artcraftandroid.capcraft.engine

import android.content.ContentResolver
import android.content.Context
import android.content.res.AssetFileDescriptor
import android.graphics.Bitmap
import android.os.CancellationSignal
import android.os.SystemClock
import android.util.Log
import android.net.Uri
import android.provider.OpenableColumns
import androidx.core.util.AtomicFile
import io.github.artcraftandroid.capcraft.core.mediaFolder
import io.github.artcraftandroid.capcraft.core.diagnosticEvent
import java.io.File
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.io.InputStream
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

/** Picked files copied into a project, so the project keeps working whatever happens to the originals. */
object Media {
    private const val TAG = "CapCraftMedia"
    private const val RESERVATION_SUFFIX = ".aurora-importing"
    private const val HEARTBEAT_INTERVAL_MS = 5_000L
    // Twelve missed heartbeats allow substantial scheduling/filesystem jitter while
    // avoiding the previous one-day delay after a process dies.
    private const val STALE_RESERVATION_MS = 60_000L
    private val indexLock = Any()

    /** Best-effort engine diagnostics; JVM unit tests run without the engine, so never let them fail. */
    private fun reportEvent(event: String, details: String) {
        runCatching { diagnosticEvent(event, details) }
    }

    /** The file in a project's folder listing the phone's media brought into it, a URI a line. */
    const val IMPORTED = "imported.txt"

    /** Copies [uri] into the project's media folder and returns the committed copy. */
    suspend fun importUri(context: Context, projectPath: String, uri: Uri, recordInProject: Boolean = true): File {
        val coroutineContext = currentCoroutineContext()
        val started = SystemClock.elapsedRealtimeNanos()
        val resolver = context.contentResolver
        var phase = "metadata"
        val phaseRef = AtomicReference(phase)
        val lastActivityNanos = AtomicLong(started)
        val bytesCopiedForHeartbeat = AtomicLong(0L)
        val lastStallEventNanos = AtomicLong(0L)
        val reservationRef = AtomicReference<File?>(null)
        var heartbeat: Job? = null
        fun setPhase(value: String) {
            phase = value
            phaseRef.set(value)
            lastActivityNanos.set(SystemClock.elapsedRealtimeNanos())
        }
        var destination: File? = null
        var reservation: File? = null
        var atomic: AtomicFile? = null
        val outputRef = AtomicReference<FileOutputStream?>(null)
        var committed = false
        var transactionComplete = false
        val inputRef = AtomicReference<InputStream?>(null)
        var cancellationHandle: kotlinx.coroutines.DisposableHandle? = null
        val cancellationSignal = CancellationSignal()
        reportEvent("media_import.start", "source=content_resolver")
        Log.i(TAG, "event=media_import.start source=content_resolver")
        try {
            heartbeat = CoroutineScope(Dispatchers.IO).launch {
                while (isActive) {
                    delay(HEARTBEAT_INTERVAL_MS)
                    reservationRef.get()?.setLastModified(System.currentTimeMillis())
                    val now = SystemClock.elapsedRealtimeNanos()
                    val idleMs = (now - lastActivityNanos.get()) / 1_000_000L
                    val previousStallEvent = lastStallEventNanos.get()
                    if (idleMs >= 5_000L &&
                        (previousStallEvent == 0L || now - previousStallEvent >= 30_000_000_000L)
                    ) {
                        lastStallEventNanos.set(now)
                        reportEvent(
                            "media_import.stall",
                            "phase=${phaseRef.get()} idle_ms=$idleMs bytes=${bytesCopiedForHeartbeat.get()}",
                        )
                    }
                }
            }
            val dir = File(mediaFolder(projectPath))
            setPhase("display_name")
            val nameStarted = SystemClock.elapsedRealtimeNanos()
            val name = safeName(displayName(resolver, uri))
            coroutineContext.ensureActive()
            val nameElapsedMs = (SystemClock.elapsedRealtimeNanos() - nameStarted) / 1_000_000L

            setPhase("reserve_destination")
            val reserved = reserveDestination(dir, name, uri.toString())
            destination = reserved.first
            reservation = reserved.second
            reservationRef.set(reserved.second)
            atomic = AtomicFile(destination)
            coroutineContext.ensureActive()

            setPhase("mime_lookup")
            val mimeStarted = SystemClock.elapsedRealtimeNanos()
            val mime = resolver.getType(uri) ?: "unknown"
            coroutineContext.ensureActive()
            val mimeElapsedMs = (SystemClock.elapsedRealtimeNanos() - mimeStarted) / 1_000_000L
            val extension = destination.extension.ifBlank { "unknown" }
            reportEvent(
                "media_import.metadata",
                "mime=$mime extension=$extension display_name_ms=$nameElapsedMs mime_lookup_ms=$mimeElapsedMs",
            )

            setPhase("open_input")
            cancellationHandle = coroutineContext[Job]?.invokeOnCompletion { cause ->
                if (cause is CancellationException) {
                    runCatching { cancellationSignal.cancel() }
                    inputRef.get()?.let { stream -> runCatching { stream.close() } }
                    outputRef.get()?.let { stream -> runCatching { stream.close() } }
                }
            }
            val openStarted = SystemClock.elapsedRealtimeNanos()
            val openedInput = runInterruptible(Dispatchers.IO) {
                openCancellableInput(resolver, uri, cancellationSignal)
            }
            inputRef.set(openedInput.first)
            coroutineContext.ensureActive()
            val openElapsedMs = (SystemClock.elapsedRealtimeNanos() - openStarted) / 1_000_000L
            reportEvent(
                "media_import.input_opened",
                "elapsed_ms=$openElapsedMs descriptor_cancellation=${openedInput.second}",
            )

            // Closing the provider stream from the Job cancellation callback is important:
            // ensureActive() alone cannot interrupt a read that is already blocked.
            val activeInput = requireNotNull(inputRef.get())

            setPhase("stage_open")
            val stagingOutput = requireNotNull(atomic).startWrite()
            outputRef.set(stagingOutput)
            val copyStarted = SystemClock.elapsedRealtimeNanos()
            var copiedBytes = 0L
            var readNanos = 0L
            var writeNanos = 0L
            var maxReadNanos = 0L
            var maxWriteNanos = 0L
            var readCalls = 0L
            var writeCalls = 0L
            var lastProgressBytes = 0L
            var lastProgressAt = copyStarted
            activeInput.use { source ->
                val buffer = ByteArray(1 shl 16)
                while (true) {
                    coroutineContext.ensureActive()
                    setPhase("copy_read")
                    val readStarted = SystemClock.elapsedRealtimeNanos()
                    val count = readProgress(source, buffer)
                    lastActivityNanos.set(SystemClock.elapsedRealtimeNanos())
                    val readElapsed = SystemClock.elapsedRealtimeNanos() - readStarted
                    readNanos += readElapsed
                    maxReadNanos = maxOf(maxReadNanos, readElapsed)
                    readCalls++
                    coroutineContext.ensureActive()
                    if (count < 0) break
                    setPhase("copy_write")
                    val writeStarted = SystemClock.elapsedRealtimeNanos()
                    stagingOutput.write(buffer, 0, count)
                    val writeElapsed = SystemClock.elapsedRealtimeNanos() - writeStarted
                    writeNanos += writeElapsed
                    maxWriteNanos = maxOf(maxWriteNanos, writeElapsed)
                    writeCalls++
                    copiedBytes += count
                    bytesCopiedForHeartbeat.set(copiedBytes)
                    lastActivityNanos.set(SystemClock.elapsedRealtimeNanos())
                    val now = SystemClock.elapsedRealtimeNanos()
                    if (copiedBytes - lastProgressBytes >= 16L * 1024 * 1024 ||
                        now - lastProgressAt >= 2_000_000_000L
                    ) {
                        val elapsedMs = (now - copyStarted) / 1_000_000L
                        val throughputMbps = if (elapsedMs > 0) copiedBytes * 8.0 / (elapsedMs * 1000.0) else 0.0
                        val throughput = "%.2f".format(java.util.Locale.US, throughputMbps)
                        reportEvent(
                            "media_import.progress",
                            "bytes=$copiedBytes elapsed_ms=$elapsedMs throughput_mbps=$throughput " +
                                "read_ms=${readNanos / 1_000_000L} write_ms=${writeNanos / 1_000_000L} " +
                                "read_calls=$readCalls write_calls=$writeCalls",
                        )
                        lastProgressBytes = copiedBytes
                        lastProgressAt = now
                    }
                }
            }
            coroutineContext.ensureActive()
            cancellationHandle?.dispose()
            cancellationHandle = null
            inputRef.set(null)
            val copyElapsedMs = (SystemClock.elapsedRealtimeNanos() - copyStarted) / 1_000_000L
            setPhase("sync_stage")
            stagingOutput.flush()
            stagingOutput.fd.sync()
            coroutineContext.ensureActive()
            setPhase("commit_media")
            requireNotNull(atomic).finishWrite(stagingOutput)
            outputRef.set(null)
            committed = true
            coroutineContext.ensureActive()

            // The index is derived metadata. Update it atomically only after the media
            // file is durable; if the index cannot be committed, roll back this media file.
            var indexElapsedMs = 0L
            if (recordInProject) {
                setPhase("project_index")
                val indexStarted = SystemClock.elapsedRealtimeNanos()
                appendImportedUris(projectPath, listOf(uri.toString()))
                indexElapsedMs = (SystemClock.elapsedRealtimeNanos() - indexStarted) / 1_000_000L
            }
            transactionComplete = true
            val elapsedMs = (SystemClock.elapsedRealtimeNanos() - started) / 1_000_000L
            val throughputMbps = if (copyElapsedMs > 0) copiedBytes * 8.0 / (copyElapsedMs * 1000.0) else 0.0
            val throughput = "%.2f".format(java.util.Locale.US, throughputMbps)
            reportEvent(
                "media_import.completed",
                "bytes=$copiedBytes total_ms=$elapsedMs name_ms=$nameElapsedMs mime_ms=$mimeElapsedMs " +
                    "open_ms=$openElapsedMs copy_ms=$copyElapsedMs index_ms=$indexElapsedMs " +
                    "read_total_ms=${readNanos / 1_000_000L} read_max_ms=${maxReadNanos / 1_000_000L} " +
                    "read_calls=$readCalls write_total_ms=${writeNanos / 1_000_000L} " +
                    "write_max_ms=${maxWriteNanos / 1_000_000L} write_calls=$writeCalls " +
                    "buffer_bytes=${1 shl 16} throughput_mbps=$throughput",
            )
            Log.i(
                TAG,
                "event=media_import.completed bytes=$copiedBytes total_ms=$elapsedMs open_ms=$openElapsedMs " +
                    "copy_ms=$copyElapsedMs throughput_mbps=$throughput",
            )
            return requireNotNull(destination)
        } catch (error: Exception) {
            val elapsedMs = (SystemClock.elapsedRealtimeNanos() - started) / 1_000_000L
            reportEvent(
                "media_import.failed",
                "phase=$phase elapsed_ms=$elapsedMs error=${error.javaClass.simpleName}",
            )
            Log.e(TAG, "event=media_import.failed phase=$phase elapsed_ms=$elapsedMs error=${error.javaClass.simpleName}")
            heartbeat?.cancel()
            cancellationHandle?.dispose()
            runCatching { cancellationSignal.cancel() }
            runCatching { inputRef.get()?.close() }
            outputRef.getAndSet(null)?.let { stream -> runCatching { atomic?.failWrite(stream) } }
            if (committed && !transactionComplete) {
                val rolledBack = destination?.delete() == true
                if (rolledBack) committed = false
            }
            throw error
        } finally {
            heartbeat?.cancel()
            cancellationHandle?.dispose()
            runCatching { inputRef.get()?.close() }
            outputRef.getAndSet(null)?.let { stream -> runCatching { atomic?.failWrite(stream) } }
            // Keep a committed-but-unindexed marker so the next import can repair the
            // derived index after an Error/process interruption. Never discard that evidence.
            if (transactionComplete || !committed) reservation?.delete()
        }
    }

    /** Copies a batch as one operation; failed index commit rolls back every newly committed file. */
    suspend fun importUris(context: Context, projectPath: String, uris: List<Uri>): List<File> {
        val imported = mutableListOf<Pair<Uri, File>>()
        try {
            for (uri in uris) {
                imported += uri to importUri(context, projectPath, uri, recordInProject = true)
            }
            currentCoroutineContext().ensureActive()
            reportEvent(
                "media_import.batch_completed",
                "items=${imported.size} bytes=${imported.sumOf { it.second.length() }}",
            )
            return imported.map { it.second }
        } catch (error: Throwable) {
            imported.forEach { (_, file) -> file.delete() }
            runCatching { removeImportedUris(projectPath, imported.map { it.first.toString() }) }
                .onFailure { rollbackError ->
                    error.addSuppressed(rollbackError)
                    reportEvent(
                        "media_import.index_rollback_failed",
                        "error=${rollbackError.javaClass.simpleName}",
                    )
                }
            reportEvent(
                "media_import.batch_rolled_back",
                "items=${imported.size} error=${error.javaClass.simpleName}",
            )
            throw error
        }
    }

    /** The media brought into the project at [projectPath], by URI. */
    fun imported(projectPath: String): Set<String> {
        // Reconcile crash leftovers whenever project media metadata is read, not only
        // when another import happens. The raw reader below avoids recovery recursion.
        runCatching { recoverStaleReservations(File(projectPath, "media")) }
        return readImportedUris(projectPath)
    }

    private fun readImportedUris(projectPath: String): Set<String> =
        runCatching {
            File(projectPath, IMPORTED).readLines().filter { it.isNotBlank() }.toSet()
        }.getOrDefault(emptySet())

    /** Saves a project's cover picture (a JPEG beside its document). */
    fun saveCover(projectPath: String, bitmap: Bitmap) {
        runCatching {
            val file = File(projectPath, "cover.jpg")
            val atomic = AtomicFile(file)
            val stream = atomic.startWrite()
            try {
                if (!bitmap.compress(Bitmap.CompressFormat.JPEG, 85, stream)) {
                    throw IllegalStateException("Could not encode project cover.")
                }
                atomic.finishWrite(stream)
            } catch (error: Exception) {
                atomic.failWrite(stream)
                throw error
            }
        }
    }

    /** Avoid a busy loop if a provider violates the usual non-empty read progress contract. */
    internal fun readProgress(input: InputStream, buffer: ByteArray): Int {
        require(buffer.isNotEmpty()) { "Read buffer must not be empty." }
        val count = input.read(buffer)
        if (count != 0) return count
        val single = input.read()
        if (single < 0) return -1
        buffer[0] = single.toByte()
        return 1
    }

    /** Reads at most [maxBytes] plus one detection byte, rejecting oversized provider streams before allocation. */
    internal fun readBoundedBytes(input: InputStream, maxBytes: Int): ByteArray {
        require(maxBytes > 0) { "Maximum input size must be positive." }
        val output = java.io.ByteArrayOutputStream(minOf(maxBytes, 8 * 1024))
        val buffer = ByteArray(8 * 1024)
        var total = 0
        while (true) {
            val remainingWithSentinel = maxBytes - total + 1
            val count = input.read(buffer, 0, minOf(buffer.size, remainingWithSentinel))
            if (count < 0) break
            if (count == 0) {
                val next = input.read()
                if (next < 0) break
                if (total == maxBytes) throw IllegalArgumentException("That file is too big to be captions.")
                output.write(next)
                total++
                continue
            }
            if (count > maxBytes - total) {
                throw IllegalArgumentException("That file is too big to be captions.")
            }
            output.write(buffer, 0, count)
            total += count
        }
        return output.toByteArray()
    }

    fun displayName(resolver: ContentResolver, uri: Uri): String {
        runCatching {
            resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) return c.getString(0) ?: "media"
            }
        }
        return uri.lastPathSegment?.substringAfterLast('/') ?: "media"
    }

    fun safeName(name: String): String =
        name.replace(Regex("[^A-Za-z0-9._ -]"), "_").trim().ifBlank { "media" }.take(80)

    /** Kept for callers that need a simple exclusive empty-file reservation. */
    fun uniqueFile(dir: File, name: String): File {
        dir.mkdirs()
        val stem = name.substringBeforeLast('.')
        val ext = name.substringAfterLast('.', "")
        var i = 0
        while (true) {
            val candidateName = when {
                i == 0 -> name
                ext.isEmpty() -> "$stem ($i)"
                else -> "$stem ($i).$ext"
            }
            val candidate = File(dir, candidateName)
            if (candidate.createNewFile()) return candidate
            i++
        }
    }

    private fun openCancellableInput(
        resolver: ContentResolver,
        uri: Uri,
        signal: CancellationSignal,
    ): Pair<InputStream, Boolean> {
        val descriptor = try {
            resolver.openAssetFileDescriptor(uri, "r", signal)
        } catch (_: UnsupportedOperationException) {
            null
        }
        if (descriptor != null) return AssetFileDescriptor.AutoCloseInputStream(descriptor) to true

        // Some providers expose a full-file descriptor but do not implement the
        // AssetFileDescriptor API. Keep the asset path first because it also
        // represents sliced assets (start offset + declared length).
        val fileDescriptor = try {
            resolver.openFileDescriptor(uri, "r", signal)
        } catch (_: UnsupportedOperationException) {
            null
        }
        if (fileDescriptor != null) {
            return android.os.ParcelFileDescriptor.AutoCloseInputStream(fileDescriptor) to true
        }

        // This legacy provider API has no CancellationSignal overload. Cancellation
        // after acquisition is best-effort via the registered stream-close callback.
        val stream = resolver.openInputStream(uri)
            ?: throw IllegalStateException("Could not read the file.")
        return stream to false
    }

    internal fun reserveDestination(dir: File, name: String, sourceUri: String): Pair<File, File> {
        if (!dir.exists() && !dir.mkdirs()) throw IllegalStateException("Could not create project media folder.")
        recoverStaleReservations(dir)
        val stem = name.substringBeforeLast('.')
        val ext = name.substringAfterLast('.', "")
        var index = 0
        while (true) {
            val candidateName = when {
                index == 0 -> name
                ext.isEmpty() -> "$stem ($index)"
                else -> "$stem ($index).$ext"
            }
            val candidate = File(dir, candidateName)
            val marker = File(dir, ".${candidate.name}$RESERVATION_SUFFIX")
            if (!candidate.exists() && marker.createNewFile()) {
                try {
                    // Persist the recovery journal before any media bytes are committed.
                    FileOutputStream(marker).use { journal ->
                        journal.write(sourceUri.toByteArray(Charsets.UTF_8))
                        journal.flush()
                        journal.fd.sync()
                    }
                    if (!candidate.exists()) return candidate to marker
                } catch (error: Exception) {
                    marker.delete()
                    throw error
                }
                marker.delete()
            }
            index++
        }
    }

    /** Reconciles only stale markers; the live import heartbeat keeps active reservations fresh. */
    private fun recoverStaleReservations(dir: File) {
        val cutoff = System.currentTimeMillis() - STALE_RESERVATION_MS
        val projectPath = dir.parentFile?.absolutePath
        dir.listFiles { file -> file.name.startsWith(".") && file.name.endsWith(RESERVATION_SUFFIX) }
            .orEmpty()
            .forEach { marker ->
                if (marker.lastModified() >= cutoff) return@forEach
                val finalName = marker.name.removePrefix(".").removeSuffix(RESERVATION_SUFFIX)
                val finalFile = File(dir, finalName)
                if (finalFile.exists() && projectPath != null) {
                    val sourceUri = runCatching { marker.readText(Charsets.UTF_8) }.getOrNull()
                    if (!sourceUri.isNullOrBlank() && !readImportedUris(projectPath).contains(sourceUri)) {
                        val repaired = runCatching {
                            synchronized(indexLock) {
                                if (!readImportedUris(projectPath).contains(sourceUri)) {
                                    appendImportedUris(projectPath, listOf(sourceUri))
                                }
                            }
                        }
                        if (repaired.isFailure) {
                            reportEvent(
                                "media_import.recovery_index_failed",
                                "error=${repaired.exceptionOrNull()?.javaClass?.simpleName ?: "unknown"}",
                            )
                            return@forEach
                        }
                        marker.delete()
                        reportEvent("media_import.recovered_commit", "index_repaired=true")
                    }
                }
                marker.delete()
            }
    }

    /** Removes only the newest matching index entries, preserving older imports of the same URI. */
    internal fun removeImportedUris(projectPath: String, uris: List<String>) {
        if (uris.isEmpty()) return
        synchronized(indexLock) {
            val atomic = AtomicFile(File(projectPath, IMPORTED))
            val previous = try {
                atomic.openRead().use { it.readBytes().toString(Charsets.UTF_8) }
            } catch (_: FileNotFoundException) {
                return
            }
            val lines = previous.split('\n').toMutableList()
            uris.forEach { uri ->
                val last = lines.indexOfLast { it == uri }
                if (last >= 0) lines.removeAt(last)
            }
            val stream = atomic.startWrite()
            try {
                stream.write(lines.joinToString("\n").toByteArray(Charsets.UTF_8))
                stream.flush()
                stream.fd.sync()
                atomic.finishWrite(stream)
            } catch (error: Exception) {
                atomic.failWrite(stream)
                reportEvent("media_import.index_rollback_failed", "error=${error.javaClass.simpleName}")
                throw error
            }
        }
    }

    internal fun appendImportedUris(projectPath: String, uris: List<String>) {
        if (uris.isEmpty()) return
        synchronized(indexLock) {
            val indexFile = File(projectPath, IMPORTED)
            val atomic = AtomicFile(indexFile)
            val previous = try {
                atomic.openRead().use { it.readBytes().toString(Charsets.UTF_8) }
            } catch (_: FileNotFoundException) {
                ""
            }
            val stream = atomic.startWrite()
            try {
                stream.write(previous.toByteArray(Charsets.UTF_8))
                for (uri in uris) {
                    stream.write(uri.toByteArray(Charsets.UTF_8))
                    stream.write('\n'.code)
                }
                stream.flush()
                stream.fd.sync()
                atomic.finishWrite(stream)
            } catch (error: Exception) {
                atomic.failWrite(stream)
                reportEvent("media_import.index_failed", "error=${error.javaClass.simpleName}")
                throw error
            }
        }
    }
}
