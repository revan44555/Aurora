// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 CapCraft contributors

package io.github.artcraftandroid.capcraft.engine

/**
 * The parts of the engine log the logs screen shows. Every line belongs to exactly one part, so the
 * editing log never carries cache or export lines and the device header stays out of the other parts.
 */
internal enum class LogSection { EDIT, CACHE_GPU, EXPORT, OTHER }

internal object LogSections {
    /** A line that starts an entry: time, level, thread, then the module that wrote it. */
    private val entryStart = Regex("""^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}\.\d+Z\s+\w+\s+\[[^\]]*\]\s+([\w:.\-]+):\s?(.*)$""")

    /**
     * Groups the lines of [text] by section, in order. A line that does not start an entry (a stack
     * trace, say) stays with the entry above it.
     */
    fun split(text: String): Map<LogSection, List<String>> {
        val out = LogSection.values().associateWith { mutableListOf<String>() }
        var current = LogSection.OTHER
        for (line in text.lineSequence()) {
            val match = entryStart.find(line)
            if (match != null) current = classify(match.groupValues[1], match.groupValues[2])
            out.getValue(current).add(line)
        }
        return out
    }

    /** The section an entry from [target] with [message] belongs to. */
    fun classify(target: String, message: String): LogSection = when {
        message.contains("event=memory.") || message.contains("event=previews.") ||
            message.contains("Vulkan") || message.contains("Adreno") || message.contains("GPU") ||
            target.startsWith("concat_render") || target.startsWith("concat_text") ||
            target.contains("pipeline_cache") -> LogSection.CACHE_GPU
        target.startsWith("concat_export") || target.startsWith("concat_media") -> LogSection.EXPORT
        target.startsWith("capcraft_android") || target.startsWith("concat_project") -> LogSection.EDIT
        else -> LogSection.OTHER
    }

    /** The last [maxLines] lines of a section, joined. Older lines are dropped so a section stays readable. */
    fun render(lines: List<String>, maxLines: Int = 800): String =
        lines.takeLast(maxLines).joinToString("\n")
}
