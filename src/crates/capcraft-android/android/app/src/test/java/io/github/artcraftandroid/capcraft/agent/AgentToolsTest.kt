package io.github.artcraftandroid.capcraft.agent

import java.io.File
import java.nio.file.Files
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class AgentToolsTest {
    private fun args(build: kotlinx.serialization.json.JsonObjectBuilder.() -> Unit) = Args(buildJsonObject(build))

    @Test
    fun argumentsAreReadWithTheirKind() {
        val a = args {
            put("name", "Holiday")
            put("seconds", 2.5)
            put("count", 3)
            put("flag", true)
            put("ids", buildJsonArray { add(JsonPrimitive("c1")); add(JsonPrimitive("c2")) })
        }
        assertEquals("Holiday", a.text("name"))
        assertEquals(2.5, a.number("seconds"), 0.0)
        assertEquals(3, a.optInt("count"))
        assertEquals(true, a.optBool("flag"))
        assertEquals(listOf("c1", "c2"), a.texts("ids"))
        assertNull(a.optText("missing"))
        assertNull(a.optNumber("missing"))
    }

    @Test
    fun aWrongOrMissingArgumentIsRefusedInWords() {
        val a = args {
            put("name", 5)
            put("seconds", "soon")
            put("count", 1.5)
            put("flag", "yes")
        }
        assertThrows(ToolFailure::class.java) { a.text("name") }
        assertThrows(ToolFailure::class.java) { a.number("seconds") }
        assertThrows(ToolFailure::class.java) { a.optInt("count") }
        assertThrows(ToolFailure::class.java) { a.optBool("flag") }
        assertThrows(ToolFailure::class.java) { a.text("absent") }
        assertThrows(ToolFailure::class.java) { a.texts("absent") }
        assertTrue(assertThrows(ToolFailure::class.java) { a.text("absent") }.message!!.contains("absent"))
    }

    @Test
    fun timeCrossesBetweenSecondsAndMicroseconds() {
        assertEquals(1_500_000L, toMicros(1.5, "t"))
        assertEquals(1.234, toSeconds(1_234_000L), 0.0)
        assertEquals(0.0, toSeconds(0L), 0.0)
        assertThrows(ToolFailure::class.java) { toMicros(-0.1, "t") }
        assertThrows(ToolFailure::class.java) { toMicros(400_000.0, "t") }
    }

    @Test
    fun aProjectIsFoundByIdOrByUniqueName() {
        val projects = listOf(ProjectRef("p1", "Holiday"), ProjectRef("p2", "Trip"), ProjectRef("p3", "trip"))
        assertEquals("p1", resolveProject("p1", projects).id)
        assertEquals("p1", resolveProject(" holiday ", projects).id)
        assertEquals("p3", resolveProject("p3", projects).id)
        val ambiguous = assertThrows(ToolFailure::class.java) { resolveProject("Trip", projects) }
        assertTrue(ambiguous.message!!.contains("p2") && ambiguous.message!!.contains("p3"))
        assertThrows(ToolFailure::class.java) { resolveProject("nothing", projects) }
        assertThrows(ToolFailure::class.java) { resolveProject("  ", projects) }
    }

    @Test
    fun theProjectIdIsTheFolderNameNeverAPath() {
        assertEquals("abc123", projectId("/data/user/0/app/files/projects/abc123"))
    }

    private fun project(): File {
        val folder = Files.createTempDirectory("aurora-project").toFile()
        File(folder, "concat.json").writeText("{\"v\":1}")
        return folder
    }

    @Test
    fun aBackupIsTakenListedAndRestored() {
        val folder = project()
        try {
            assertTrue(Backups.list(folder).isEmpty())
            val first = Backups.snapshot(folder, 1_765_000_000_000L)
            assertNotNull(first)
            File(folder, "concat.json").writeText("{\"v\":2}")
            val second = Backups.snapshot(folder, 1_765_000_005_000L)
            assertEquals(listOf(second, first), Backups.list(folder))

            assertTrue(Backups.restore(folder, first!!))
            assertEquals("{\"v\":1}", File(folder, "concat.json").readText())
            assertFalse(File(folder, "concat.json.restoring").exists())
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun twoBackupsInTheSameSecondKeepBoth() {
        val folder = project()
        try {
            val a = Backups.snapshot(folder, 1_765_000_000_000L)
            val b = Backups.snapshot(folder, 1_765_000_000_000L)
            assertTrue(a != b)
            assertEquals(2, Backups.list(folder).size)
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun onlyTheNewestTenBackupsAreKept() {
        val folder = project()
        try {
            val names = (0 until 12).map { Backups.snapshot(folder, 1_765_000_000_000L + it * 2_000L)!! }
            val kept = Backups.list(folder)
            assertEquals(10, kept.size)
            assertEquals(names.last(), kept.first())
            assertFalse(names.first() in kept)
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun aBackupNameCannotReachOutsideTheFolder() {
        val folder = project()
        try {
            Backups.snapshot(folder)
            assertFalse(Backups.restore(folder, "../concat"))
            assertFalse(Backups.restore(folder, "20200101-000000"))
            assertNull(Backups.snapshot(File(folder, "no-such-project")))
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun theLogReaderGivesTheNewestLogTailWithPrivateDetailsRemoved() {
        val folder = Files.createTempDirectory("aurora-logs").toFile()
        try {
            File(folder, "concat-2026-12-18.log").writeText("old run\n")
            File(folder, "concat-2026-12-19.log").writeText(
                "line one\nopened content://media/external/video/42 ok\nAuthorization: Bearer abc.def.ghi\nlast line\n",
            )
            File(folder, "concat-crash-2026-12-19.log").writeText("boom\n")

            val text = LogReader.read(folder, crash = false, lines = 3)
            assertTrue(text.startsWith("concat-2026-12-19.log\n"))
            assertFalse(text.contains("line one"))
            assertFalse(text.contains("content://"))
            assertFalse(text.contains("abc.def.ghi"))
            assertTrue(text.contains("last line"))

            assertTrue(LogReader.read(folder, crash = true, lines = 10).contains("boom"))
            assertEquals("No log has been written yet.", LogReader.read(File(folder, "nope"), crash = false, lines = 5))
            assertEquals("No crash log has been written.", LogReader.read(File(folder, "nope"), crash = true, lines = 5))
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun everyToolFitsWhatTheRelayAccepts() {
        val tools = AgentTools.all
        assertTrue(tools.size in 1..32)
        assertEquals(tools.size, tools.map { it.name }.toSet().size)
        for (tool in tools) {
            assertTrue(tool.name, Regex("^[A-Za-z0-9_-]{1,64}$").matches(tool.name))
            assertTrue(tool.name, tool.description.length in 1..2000)
            val listing: JsonObject = tool.listing()
            assertTrue(tool.name, listing["inputSchema"].toString().length <= 8_000)
            // every required argument is described
            for (needed in tool.required) assertTrue("${tool.name} needs $needed", needed in tool.properties.keys)
            val readOnly = listing["annotations"]!!.jsonObject["readOnlyHint"]!!.jsonPrimitive.content
            assertEquals(tool.name, (!tool.edits).toString(), readOnly)
        }
        val required = tools.first { it.name == "split_clip" }.listing()["inputSchema"]!!.jsonObject["required"]!!.jsonArray
        assertEquals(JsonArray(listOf("project", "clip", "at_seconds").map { JsonPrimitive(it) }), required)
    }

    @Test
    fun theToolsThatChangeAProjectAreMarkedAsEditing() {
        val editing = AgentTools.all.filter { it.edits }.map { it.name }.toSet()
        assertTrue("delete_clips" in editing && "split_clip" in editing && "restore_backup" in editing)
        val reading = AgentTools.all.filter { !it.edits }.map { it.name }.toSet()
        assertTrue("get_project" in reading && "get_frame" in reading && "get_logs" in reading && "list_projects" in reading)
    }
}
