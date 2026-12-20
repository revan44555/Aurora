package io.github.artcraftandroid.capcraft.agent

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupsTest {
    private fun project(): File =
        File.createTempFile("aurora", "project").also {
            it.delete()
            it.mkdirs()
            File(it, "concat.json").writeText("{\"v\":1}")
        }

    @Test
    fun counters_sort_as_numbers_so_ten_is_newer_than_nine() {
        val project = project()
        val folder = File(project, Backups.FOLDER).also { it.mkdirs() }
        for (name in listOf("20261219-101010", "20261219-101010-9", "20261219-101010-10")) {
            File(folder, "$name.json").writeText("{}")
        }
        assertEquals(
            listOf("20261219-101010-10", "20261219-101010-9", "20261219-101010"),
            Backups.list(project),
        )
    }

    @Test
    fun has_accepts_only_an_existing_well_formed_name() {
        val project = project()
        File(project, Backups.FOLDER).mkdirs()
        File(File(project, Backups.FOLDER), "20261219-101010.json").writeText("{}")
        assertTrue(Backups.has(project, "20261219-101010"))
        assertFalse(Backups.has(project, "20261219-999999"))
        assertFalse(Backups.has(project, "../concat"))
    }
}
