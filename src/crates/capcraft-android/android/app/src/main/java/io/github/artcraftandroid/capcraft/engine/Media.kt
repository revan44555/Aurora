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

/** Picked files copied into a project, so the project keeps working whatever happens to the originals. */
object Media {
    /** Copies [uri] into the project's media folder and returns the copy. */
    fun importUri(context: Context, projectPath: String, uri: Uri): File {
        val started = SystemClock.elapsedRealtimeNanos()
        val resolver = context.contentResolver
        var out: File? = null
        diagnosticEvent("media_import.start", "source=content_resolver")
        Log.i(TAG, "event=media_import.start source=content_resolver")
        try {
            val dir = File(mediaFolder(projectPath))
            val name = safeName(displayName(resolver, uri))
            val destination = uniqueFile(dir, name)
            out = destination
            val mime = resolver.getType(uri) ?: "unknown"
            val extension = destination.extension.ifBlank { "unknown" }
            diagnosticEvent("media_import.metadata", "mime=$mime extension=$extension")
            val copiedBytes = resolver.openInputStream(uri)?.use { input ->
                FileOutputStream(destination).use { output -> input.copyTo(output, 1 shl 16) }
            } ?: throw IllegalStateException("Could not read the file.")
            // kept so the picker can mark what is in this project already
            runCatching { File(projectPath, IMPORTED).appendText(uri.toString() + "\n") }
            val elapsedMs = (SystemClock.elapsedRealtimeNanos() - started) / 1_000_000L
            val throughputMbps = if (elapsedMs > 0) copiedBytes * 8.0 / (elapsedMs * 1000.0) else 0.0
            val throughput = "%.2f".format(java.util.Locale.US, throughputMbps)
            diagnosticEvent("media_import.completed", "bytes=$copiedBytes elapsed_ms=$elapsedMs throughput_mbps=$throughput")
            Log.i(TAG, "event=media_import.completed bytes=$copiedBytes elapsed_ms=$elapsedMs throughput_mbps=$throughput")
            return destination
        } catch (error: Exception) {
            val elapsedMs = (SystemClock.elapsedRealtimeNanos() - started) / 1_000_000L
            diagnosticEvent("media_import.failed", "elapsed_ms=$elapsedMs error=${error.javaClass.simpleName}")
            Log.e(TAG, "event=media_import.failed elapsed_ms=$elapsedMs error=${error.javaClass.simpleName}")
            out?.delete()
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
        var f = File(dir, name)
        var i = 1
        val stem = name.substringBeforeLast('.')
        val ext = name.substringAfterLast('.', "")
        while (f.exists()) {
            f = File(dir, if (ext.isEmpty()) "$stem ($i)" else "$stem ($i).$ext")
            i++
        }
        return f
    }
}
