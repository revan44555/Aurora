// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 CapCraft contributors

package io.github.artcraftandroid.capcraft.engine

import org.junit.Assert.assertEquals
import org.junit.Test

class LogSectionsTest {
    private fun entry(target: String, message: String) =
        "2026-12-20 17:25:53.083Z INFO  [capcraft-warm] $target: $message"

    @Test
    fun each_line_lands_in_one_section() {
        val text = listOf(
            entry("concat_host::logs", "Concat 0.2.8 · android-aarch64"),
            entry("capcraft_android", "CapCraft engine 0.2.8 started"),
            entry("concat_project", "clip moved"),
            entry("concat_render::pipeline_cache", "compositor: 161026 bytes written"),
            entry("capcraft_android", "DIAGNOSTIC event=memory.trim elapsed_us=505"),
            entry("concat_export", "previews draw on Adreno (TM) 610 (IntegratedGpu, Vulkan)"),
            entry("concat_media::encode", "frame 12 written"),
        ).joinToString("\n")

        val parts = LogSections.split(text)
        assertEquals(listOf("2026-12-20 17:25:53.083Z INFO  [capcraft-warm] capcraft_android: CapCraft engine 0.2.8 started",
            "2026-12-20 17:25:53.083Z INFO  [capcraft-warm] concat_project: clip moved"), parts.getValue(LogSection.EDIT))
        assertEquals(3, parts.getValue(LogSection.CACHE_GPU).size)
        assertEquals(listOf("2026-12-20 17:25:53.083Z INFO  [capcraft-warm] concat_media::encode: frame 12 written"),
            parts.getValue(LogSection.EXPORT))
        assertEquals(1, parts.getValue(LogSection.OTHER).size)
    }

    @Test
    fun a_continuation_line_stays_with_the_entry_above_it() {
        val text = listOf(
            entry("capcraft_android", "something failed"),
            "    at io.github.artcraftandroid.Foo.bar(Foo.kt:12)",
        ).joinToString("\n")

        val edit = LogSections.split(text).getValue(LogSection.EDIT)
        assertEquals(2, edit.size)
    }

    @Test
    fun the_last_lines_are_kept_when_a_section_is_long() {
        val lines = (1..10).map { "line $it" }
        assertEquals("line 8\nline 9\nline 10", LogSections.render(lines, maxLines = 3))
    }
}
