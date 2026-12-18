package io.github.artcraftandroid.capcraft

import android.content.Context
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
    internal external fun surfaceOpen(pathUtf8: ByteArray, surface: Surface): Long

    @JvmStatic
    internal external fun surfaceNext(handle: Long): LongArray?

    @JvmStatic
    internal external fun surfaceSeek(handle: Long, positionUs: Long): Boolean

    @JvmStatic
    internal external fun surfaceClose(handle: Long)

    fun start(context: Context) {
        System.loadLibrary("capcraft_android")
        init(context.applicationContext)
    }
}
