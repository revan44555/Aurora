package io.github.artcraftandroid.capcraft.agent

import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Copies of a project's document taken before an assistant changes it, kept in the project's own
 * folder. Only the small document is copied, never the media, so a backup costs almost nothing.
 */
internal object Backups {
    const val FOLDER = "ai-backups"
    private const val DOCUMENT = "concat.json"
    private const val KEEP = 10
    private val NAME = Regex("^\\d{8}-\\d{6}(-\\d+)?$")
    /** The timestamp part of a backup name: yyyyMMdd-HHmmss. */
    private const val BASE_LENGTH = 15

    /** Copies the document into the backups folder; the new backup's name, or null if there is no document. */
    fun snapshot(project: File, nowMs: Long = System.currentTimeMillis()): String? {
        val document = File(project, DOCUMENT)
        if (!document.isFile) return null
        val folder = File(project, FOLDER)
        if (!folder.isDirectory && !folder.mkdirs()) return null
        val base = SimpleDateFormat("yyyyMMdd-HHmmss", Locale.US).format(Date(nowMs))
        var name = base
        var again = 1
        while (File(folder, "$name.json").exists()) name = "$base-${again++}"
        document.copyTo(File(folder, "$name.json"))
        prune(folder)
        return name
    }

    /** Backup names, newest first. A counter sorts as a number, so "-10" comes after "-9". */
    fun list(project: File): List<String> =
        File(project, FOLDER).listFiles().orEmpty()
            .filter { it.isFile && it.name.endsWith(".json") && NAME.matches(it.name.removeSuffix(".json")) }
            .map { it.name.removeSuffix(".json") }
            .sortedWith(compareByDescending<String> { it.take(BASE_LENGTH) }
                .thenByDescending { it.drop(BASE_LENGTH).removePrefix("-").toIntOrNull() ?: 0 })

    /** Whether a backup with exactly this name exists. Checked before anything is changed. */
    fun has(project: File, name: String): Boolean =
        NAME.matches(name) && File(File(project, FOLDER), "$name.json").isFile

    /** Puts a backup back as the project's document, in one step. False if there is no such backup. */
    fun restore(project: File, name: String): Boolean {
        if (!NAME.matches(name)) return false
        val source = File(File(project, FOLDER), "$name.json")
        if (!source.isFile) return false
        val temporary = File(project, "$DOCUMENT.restoring")
        return try {
            source.copyTo(temporary, overwrite = true)
            Files.move(temporary.toPath(), File(project, DOCUMENT).toPath(), StandardCopyOption.ATOMIC_MOVE)
            true
        } catch (e: java.io.IOException) {
            temporary.delete()
            false
        }
    }

    private fun prune(folder: File) {
        val names = list(folder.parentFile ?: return)
        for (old in names.drop(KEEP)) File(folder, "$old.json").delete()
    }
}
