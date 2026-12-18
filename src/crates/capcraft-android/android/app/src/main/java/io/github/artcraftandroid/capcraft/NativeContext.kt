package io.github.artcraftandroid.capcraft

import android.content.Context
import android.hardware.HardwareBuffer
import android.view.Surface

/**
 * Hands the Java VM and the app's context to the engine (its sound device opens through them). The
 * bindings load the library through JNA, which skips `JNI_OnLoad`; loading it here once with
 * `System.loadLibrary` runs it.
 */
object NativeContext {
    @JvmStatic
    private external fun init(context: Context)

    // These calls are made only by SurfaceDecodeSession's single-threaded
    // executor. The native handle is an opaque, thread-affine decoder owner.
    @JvmStatic
    external fun surfaceOpen(pathUtf8: ByteArray, surface: Surface): Long

    @JvmStatic
    external fun surfaceNext(handle: Long): LongArray?

    @JvmStatic
    external fun surfaceSeek(handle: Long, positionUs: Long): Boolean

    @JvmStatic
    external fun surfaceClose(handle: Long)

    @JvmStatic
    external fun surfaceHardwareBufferAcquire(buffer: HardwareBuffer): Long

    @JvmStatic
    external fun surfaceHardwareBufferRelease(handle: Long)

    fun start(context: Context) {
        System.loadLibrary("capcraft_android")
        init(context.applicationContext)
    }
}
