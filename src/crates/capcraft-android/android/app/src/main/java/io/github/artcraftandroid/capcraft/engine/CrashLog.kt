package io.github.artcraftandroid.capcraft.engine

import java.io.File
import java.io.PrintWriter
import java.io.RandomAccessFile
import java.io.StringWriter

/**
 * Persists an uncaught Kotlin crash where the Logs screen looks.
 *
 * The engine logs its own runs (and its native crashes) into one
 * `concat-<instant>.log` per process, but a crash on the Kotlin side kills
 * the process without a single line anywhere in that folder: the next
 * launch opens a fresh file and the crashed run ends mid-line with no trace
 * of why. This writes one self-contained `concat-crash-<instant>.log`
 * instead: the Java stack, plus the tail of the crashed run's engine log,
 * so a report carries both halves of the story.
 */
object CrashLog {
    private const val PREFIX = "concat-crash-"
    private const val SUFFIX = ".log"
    private const val RUN_LOG_PREFIX = "concat-"
    private const val TAIL_BYTES = 96 * 1024
    private const val STACK_BYTES = 16 * 1024

    /** Writes the crash out, or gives back `null` when nothing could be kept. */
    fun write(
        folder: File,
        threadName: String?,
        throwable: Throwable,
        version: String,
        nowMillis: Long = System.currentTimeMillis(),
    ): File? =
        runCatching {
            folder.mkdirs()
            val file = File(folder, "$PREFIX${stamp(nowMillis)}$SUFFIX")
            file.appendText(report(folder, threadName, throwable, version, nowMillis), Charsets.UTF_8)
            file
        }.getOrNull()

    /** `20261208-080032`, UTC, the engine log file name's own shape. */
    internal fun stamp(nowMillis: Long): String =
        java.time.format.DateTimeFormatter.ofPattern("yyyyMMdd-HHmmss")
            .withZone(java.time.ZoneOffset.UTC)
            .format(java.time.Instant.ofEpochMilli(nowMillis))

    internal fun report(
        folder: File?,
        threadName: String?,
        throwable: Throwable,
        version: String,
        nowMillis: Long,
    ): String {
        val stack = StringWriter().also { throwable.printStackTrace(PrintWriter(it)) }.toString()
        return buildString {
            append("Aurora ")
            append(version)
            append(" crashed at ")
            append(java.time.Instant.ofEpochMilli(nowMillis))
            append(" in thread \"")
            append(threadName ?: "?")
            append("\"\n\n")
            append(stack.bounded(STACK_BYTES))
            append('\n')
            folder?.let { newestRunLogIn(it) }?.let { runLog ->
                append("--- engine log tail: ")
                append(runLog.name)
                append(" ---\n")
                append(tail(runLog).bounded(TAIL_BYTES))
                append('\n')
            }
        }
    }

    private fun newestRunLogIn(folder: File): File? =
        folder.listFiles().orEmpty()
            .filter {
                it.isFile && it.name.startsWith(RUN_LOG_PREFIX) &&
                    it.name.endsWith(SUFFIX) && !it.name.startsWith(PREFIX)
            }
            .maxByOrNull { it.name }

    private fun tail(file: File): String =
        runCatching {
            val length = file.length()
            val start = (length - TAIL_BYTES).coerceAtLeast(0L)
            val text = RandomAccessFile(file, "r").use { input ->
                input.seek(start)
                val bytes = ByteArray((length - start).toInt())
                input.readFully(bytes)
                String(bytes, Charsets.UTF_8)
            }
            // A mid-line start would begin with half a line; a whole-file read
            // begins at the real first line and keeps it.
            if (start == 0L) text else text.substringAfter('\n', "")
        }.getOrDefault("")

    /** Cut the byte length down; a multi-byte character that loses its tail decodes harmlessly. */
    private fun String.bounded(maxBytes: Int): String {
        val bytes = toByteArray(Charsets.UTF_8)
        if (bytes.size <= maxBytes) return this
        return String(bytes, 0, maxBytes, Charsets.UTF_8) + "\n[truncated]"
    }
}
