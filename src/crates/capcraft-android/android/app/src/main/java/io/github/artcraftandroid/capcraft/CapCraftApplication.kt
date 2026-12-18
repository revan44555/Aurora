package io.github.artcraftandroid.capcraft

import android.app.ActivityManager
import android.app.Application
import android.os.Debug
import android.os.PowerManager
import android.system.Os
import android.util.Log
import io.github.artcraftandroid.capcraft.core.init
import io.github.artcraftandroid.capcraft.core.trimMemory
import io.github.artcraftandroid.capcraft.engine.CrashLog
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.launch

// ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW, which the SDK marks as deprecated. Named
// differently: an inherited constant of the same name would shadow this one. The value is
// fixed platform ABI (10), and this app still needs the signal on every API level it supports.
private const val RUNNING_LOW_TRIM_LEVEL = 10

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
                val memoryClassBytes = getSystemService(ActivityManager::class.java)
                    ?.memoryClass
                    ?.takeIf { it > 0 }
                    ?.toLong()
                    ?.times(1024L * 1024L)
                if (memoryClassBytes != null) {
                    Os.setenv("AURORA_APP_MEMORY_LIMIT_BYTES", memoryClassBytes.toString(), true)
                }
                // Where the GPU's compiled pipelines are kept between launches; phone
                // Vulkan drivers leave that caching to the application.
                File(cacheDir, "pipelines").mkdirs()
                Os.setenv("AURORA_PIPELINE_CACHE_DIR", File(cacheDir, "pipelines").absolutePath, true)
                File(cacheDir, "exports").mkdirs()
                // Load the JNI library first: JNI_OnLoad registers the Java VM with
                // FFmpeg before UniFFI starts the engine or any worker can open a decoder.
                NativeContext.start(this@CapCraftApplication)
                init(filesDir.absolutePath, cacheDir.absolutePath)
                engineLoaded = true
            }
        }
    }

    @Volatile
    private var engineLoaded = false

    override fun onCreate() {
        super.onCreate()
        installCrashLog()
        io.github.artcraftandroid.capcraft.mcp.McpAccess.restore(this)
        io.github.artcraftandroid.capcraft.cloud.CloudLink.restore(this)
        // Thermal observation only: do not throttle decoding/export until measurements
        // establish a device-safe policy. Android 10+ is guaranteed by minSdk 29.
        getSystemService(PowerManager::class.java)?.addThermalStatusListener(mainExecutor) { status ->
            val label = when (status) {
                PowerManager.THERMAL_STATUS_NONE -> "none"
                PowerManager.THERMAL_STATUS_LIGHT -> "light"
                PowerManager.THERMAL_STATUS_MODERATE -> "moderate"
                PowerManager.THERMAL_STATUS_SEVERE -> "severe"
                PowerManager.THERMAL_STATUS_CRITICAL -> "critical"
                PowerManager.THERMAL_STATUS_EMERGENCY -> "emergency"
                PowerManager.THERMAL_STATUS_SHUTDOWN -> "shutdown"
                else -> "unknown"
            }
            Log.i("AuroraThermal", "thermalStatus=$label level=$status")
        }
    }

    /**
     * A crash on the Kotlin side kills the process without a line anywhere the
     * Logs screen reads, and the next launch opens a fresh run log over the
     * evidence. Keep the stack - and the crashed run's engine log tail - in a
     * crash file of its own, then hand the crash to the system as before.
     */
    private fun installCrashLog() {
        val logs = File(filesDir, "engine/logs")
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, throwable ->
            val version = runCatching {
                packageManager.getPackageInfo(packageName, 0).versionName ?: "?"
            }.getOrDefault("?")
            CrashLog.write(logs, thread.name, throwable, version)
            previous?.uncaughtException(thread, throwable)
        }
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (!engineLoaded || level < RUNNING_LOW_TRIM_LEVEL) return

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
