package io.github.artcraftandroid.capcraft.engine

import android.content.ContentResolver
import android.content.Context
import android.graphics.Bitmap
import android.os.SystemClock
import android.util.Log
import android.net.Uri
import android.provider.OpenableColumns
import io.github.artcraftandroid.capcraft.core.mediaFolder
import io.github.artcraftandroid.capcraft.core.diagnosticEvent
import java.io.File
import java.io.FileOutputStream
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

/** Picked files copied into a project, so the project keeps working whatever happens to the originals. */
object Media {
    /** Copies [uri] into the project's media folder and returns the copy. */
    suspend fun importUri(context: Context, projectPath: String, uri: Uri, recordInProject: Boolean = true): File {
        val coroutineContext = currentCoroutineContext()
        val started = SystemClock.elapsedRealtimeNanos()
        val resolver = context.contentResolver
        var out: File? = null
        diagnosticEvent("media_import.start", "source=content_resolver")
        Log.i(TAG, "event=media_import.start source=content_resolver")
        try {
            val dir = File(mediaFolder(projectPath))
            val nameStarted = SystemClock.elapsedRealtimeNanos()
            val name = safeName(displayName(resolver, uri))
            val nameElapsedMs = (SystemClock.elapsedRealtimeNanos() - nameStarted) / 1_000_000L
            val destination = uniqueFile(dir, name)
            out = destination

            val mimeStarted = SystemClock.elapsedRealtimeNanos()
            val mime = resolver.getType(uri) ?: "unknown"
            val mimeElapsedMs = (SystemClock.elapsedRealtimeNanos() - mimeStarted) / 1_000_000L
            val extension = destination.extension.ifBlank { "unknown" }
            diagnosticEvent(
                "media_import.metadata",
                "mime=$mime extension=$extension display_name_ms=$nameElapsedMs mime_lookup_ms=$mimeElapsedMs",
            )

            val openStarted = SystemClock.elapsedRealtimeNanos()
            val input = resolver.openInputStream(uri) ?: throw IllegalStateException("Could not read the file.")
            val openElapsedMs = (SystemClock.elapsedRealtimeNanos() - openStarted) / 1_000_000L
            diagnosticEvent("media_import.input_opened", "elapsed_ms=$openElapsedMs")
            val copyStarted = SystemClock.elapsedRealtimeNanos()
            var copiedBytes = 0L
            var lastProgressBytes = 0L
            var lastProgressAt = copyStarted
            input.use { source ->
                FileOutputStream(destination).use { output ->
                    val buffer = ByteArray(1 shl 16)
                    while (true) {
                        coroutineContext.ensureActive()
                        val count = source.read(buffer)
                        coroutineContext.ensureActive()
                        if (count < 0) break
                        if (count == 0) continue
                        output.write(buffer, 0, count)
                        copiedBytes += count
                        val now = SystemClock.elapsedRealtimeNanos()
                        if (copiedBytes - lastProgressBytes >= 16L * 1024 * 1024 ||
                            now - lastProgressAt >= 2_000_000_000L
                        ) {
                            val elapsedMs = (now - copyStarted) / 1_000_000L
                            val throughputMbps = if (elapsedMs > 0) copiedBytes * 8.0 / (elapsedMs * 1000.0) else 0.0
                            val throughput = "%.2f".format(java.util.Locale.US, throughputMbps)
                            diagnosticEvent(
                                "media_import.progress",
                                "bytes=$copiedBytes elapsed_ms=$elapsedMs throughput_mbps=$throughput",
                            )
                            lastProgressBytes = copiedBytes
                            lastProgressAt = now
                        }
                    }
                }
            }
            val copyElapsedMs = (SystemClock.elapsedRealtimeNanos() - copyStarted) / 1_000_000L
            // kept so the picker can mark what is in this project already
            val indexStarted = SystemClock.elapsedRealtimeNanos()
            if (recordInProject) runCatching { File(projectPath, IMPORTED).appendText(uri.toString() + "\n") }
            val indexElapsedMs = (SystemClock.elapsedRealtimeNanos() - indexStarted) / 1_000_000L
            val elapsedMs = (SystemClock.elapsedRealtimeNanos() - started) / 1_000_000L
            val throughputMbps = if (copyElapsedMs > 0) copiedBytes * 8.0 / (copyElapsedMs * 1000.0) else 0.0
            val throughput = "%.2f".format(java.util.Locale.US, throughputMbps)
            diagnosticEvent(
                "media_import.completed",
                "bytes=$copiedBytes total_ms=$elapsedMs name_ms=$nameElapsedMs mime_ms=$mimeElapsedMs " +
                    "open_ms=$openElapsedMs copy_ms=$copyElapsedMs index_ms=$indexElapsedMs throughput_mbps=$throughput",
            )
            Log.i(
                TAG,
                "event=media_import.completed bytes=$copiedBytes total_ms=$elapsedMs open_ms=$openElapsedMs " +
                    "copy_ms=$copyElapsedMs throughput_mbps=$throughput",
            )
            return destination
        } catch (error: Exception) {
            val elapsedMs = (SystemClock.elapsedRealtimeNanos() - started) / 1_000_000L
            diagnosticEvent("media_import.failed", "elapsed_ms=$elapsedMs error=${error.javaClass.simpleName}")
            Log.e(TAG, "event=media_import.failed elapsed_ms=$elapsedMs error=${error.javaClass.simpleName}")
            out?.delete()
            throw error
        }
    }

    /** Copies a batch as one operation; if any copy is cancelled or fails, earlier copies are rolled back. */
    suspend fun importUris(context: Context, projectPath: String, uris: List<Uri>): List<File> {
        val imported = mutableListOf<Pair<Uri, File>>()
        try {
            for (uri in uris) {
                imported += uri to importUri(context, projectPath, uri, recordInProject = false)
            }
            currentCoroutineContext().ensureActive()
            if (imported.isNotEmpty()) {
                runCatching {
                    File(projectPath, IMPORTED).appendText(imported.joinToString(separator = "") { "${it.first}\n" })
                }
            }
            diagnosticEvent(
                "media_import.batch_completed",
                "items=${imported.size} bytes=${imported.sumOf { it.second.length() }}",
            )
            return imported.map { it.second }
        } catch (error: Throwable) {
            imported.forEach { (_, file) -> file.delete() }
            diagnosticEvent(
                "media_import.batch_rolled_back",
                "items=${imported.size} error=${error.javaClass.simpleName}",
            )
            throw error
        }
    }

    private const val TAG = "CapCraftMedia"

    /** The file in a project's folder listing the phone's media brought into it, a URI a line. */
    const val IMPORTED = "imported.txt"

    /** The media brought into the project at [projectPath], by URI. */
    fun imported(projectPath: String): Set<String> =
        runCatching { File(projectPath, IMPORTED).readLines().filter { it.isNotBlank() }.toSet() }.getOrDefault(emptySet())

    /** Saves a project's cover picture (a JPEG beside its document). */
    fun saveCover(projectPath: String, bitmap: Bitmap) {
        runCatching {
            val file = File(projectPath, "cover.jpg")
            val tmp = File(projectPath, "cover.jpg.tmp")
            FileOutputStream(tmp).use { bitmap.compress(Bitmap.CompressFormat.JPEG, 85, it) }
            tmp.renameTo(file)
        }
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
            // Reserve the destination atomically so concurrent imports cannot overwrite one another.
            if (candidate.createNewFile()) return candidate
            i++
        }
    }
}
