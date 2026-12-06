package io.github.artcraftandroid.capcraft

import android.app.ActivityManager
import android.app.Application
import android.content.ComponentCallbacks2
import android.os.Debug
import android.system.Os
import android.util.Log
import io.github.artcraftandroid.capcraft.core.init
import io.github.artcraftandroid.capcraft.core.trimMemory
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.launch

class CapCraftApplication : Application() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /** The engine, started once per process on a background thread. */
    val engine: Deferred<Result<Unit>> by lazy {
        scope.async {
            runCatching {
                // Rust's temporary folder and home on Android are not the app's own: point them at
                // it before the library first reads them.
                Os.setenv("TMPDIR", cacheDir.absolutePath, true)
                Os.setenv("HOME", filesDir.absolutePath, true)
                File(cacheDir, "exports").mkdirs()
                init(filesDir.absolutePath, cacheDir.absolutePath)
                NativeContext.start(this@CapCraftApplication)
                engineLoaded = true
            }
        }
    }

    @Volatile
    private var engineLoaded = false

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (!engineLoaded || level < ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) return

        // The native preview monitor owns decoded CPU frames and reader state. Android's
        // RUNNING_LOW signal arrives before the process is in the background, so release that
        // reclaimable working set early instead of waiting only for UI_HIDDEN.
        val activityManager = getSystemService(ActivityManager::class.java)
        val memory = ActivityManager.MemoryInfo()
        activityManager?.getMemoryInfo(memory)
        val runtime = Runtime.getRuntime()
        val heapUsed = runtime.totalMemory() - runtime.freeMemory()
        val nativeHeap = Debug.getNativeHeapAllocatedSize()
        Log.w(
            "AuroraMemory",
            "memory pressure level=$level availableBytes=${if (activityManager != null) memory.availMem else -1L} " +
                "lowMemory=${if (activityManager != null) memory.lowMemory else "unknown"} " +
                "javaHeapUsedBytes=$heapUsed javaHeapMaxBytes=${runtime.maxMemory()} nativeHeapBytes=$nativeHeap; trimming preview cache",
        )
        scope.launch { runCatching { trimMemory() } }
    }
}
