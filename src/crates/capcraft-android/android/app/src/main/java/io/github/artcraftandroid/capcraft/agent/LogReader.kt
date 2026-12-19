package io.github.artcraftandroid.capcraft.agent

import io.github.artcraftandroid.capcraft.engine.redactLog
import java.io.File
import java.io.RandomAccessFile

/** Reads the end of Aurora's own logs for an assistant: the newest file, with private details removed. */
internal object LogReader {
    private const val RUN_PREFIX = "concat-"
    private const val CRASH_PREFIX = "concat-crash-"
    private const val MAX_BYTES = 256 * 1024
    private const val MAX_CHARS = 24_000

    /** The last [lines] lines of the newest run log, or of the newest crash log when [crash]. */
    fun read(folder: File, crash: Boolean, lines: Int): String {
        val file = newest(folder, crash)
            ?: return if (crash) "No crash log has been written." else "No log has been written yet."
        val last = tail(file).trimEnd('\n', '\r').lines().takeLast(lines.coerceIn(1, 500)).joinToString("\n")
        val safe = redactLog(last)
        val bounded = if (safe.length > MAX_CHARS) "…" + safe.takeLast(MAX_CHARS) else safe
        return file.name + "\n" + bounded
    }

    internal fun newest(folder: File, crash: Boolean): File? =
        folder.listFiles().orEmpty()
            .filter {
                it.isFile && it.name.endsWith(".log") && it.name.startsWith(RUN_PREFIX) &&
                    it.name.startsWith(CRASH_PREFIX) == crash
            }
            .maxByOrNull { it.name }

    private fun tail(file: File): String {
        val length = file.length()
        val start = (length - MAX_BYTES).coerceAtLeast(0L)
        val text = RandomAccessFile(file, "r").use { input ->
            input.seek(start)
            val bytes = ByteArray((length - start).toInt())
            input.readFully(bytes)
            String(bytes, Charsets.UTF_8)
        }
        // starting mid-file begins with half a line
        return if (start == 0L) text else text.substringAfter('\n', "")
    }
}
