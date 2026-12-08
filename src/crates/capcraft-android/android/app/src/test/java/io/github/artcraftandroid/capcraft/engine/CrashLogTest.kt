package io.github.artcraftandroid.capcraft.engine

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CrashLogTest {
    @Test
    fun aCrashIsKeptWhereTheLogsScreenLooks() {
        val folder = Files.createTempDirectory("aurora-crash").toFile()
        try {
            val error = IllegalStateException("playback blew up")
            val file = CrashLog.write(folder, "main", error, "0.2.8", 1_765_000_000_000L)
            assertNotNull(file)
            file as File
            assertTrue(file.name.startsWith("concat-crash-"))
            assertTrue(file.name.endsWith(".log"))
            val text = file.readText()
            assertTrue(text.contains("Aurora 0.2.8"))
            assertTrue(text.contains("in thread \"main\""))
            assertTrue(text.contains("java.lang.IllegalStateException: playback blew up"))
            assertTrue(text.contains("at io.github.artcraftandroid.capcraft.engine.CrashLogTest"))
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun theCrashedRunsEngineLogTailRidesAlong() {
        val folder = Files.createTempDirectory("aurora-crash-tail").toFile()
        try {
            File(folder, "concat-20261208-080032.log").writeText(
                "first line\nmiddle line\nFATAL crash: SIGSEGV at 0x10 in libexample.so+0x1a2b3c\n",
            )
            // An older run and an earlier crash file must not win the newest slot.
            File(folder, "concat-20261207-101010.log").writeText("older\n")
            File(folder, "concat-crash-20261207-101010.log").writeText("earlier crash\n")

            val file = CrashLog.write(folder, "main", RuntimeException("died"), "0.2.8", 1_765_000_003_000L)
            assertNotNull(file)
            val text = file!!.readText()
            assertTrue(text.contains("--- engine log tail: concat-20261208-080032.log ---"))
            assertTrue(text.contains("FATAL crash: SIGSEGV"))
            assertTrue(!text.contains("earlier crash"))
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun twoCrashesInOneSecondLandInOneFile() {
        val folder = Files.createTempDirectory("aurora-crash-twice").toFile()
        try {
            val at = 1_765_000_000_000L
            CrashLog.write(folder, "main", RuntimeException("first"), "0.2.8", at)
            val file = CrashLog.write(folder, "pool-1", RuntimeException("second"), "0.2.8", at)
            assertNotNull(file)
            val crashFiles = folder.listFiles().orEmpty().filter { it.name.startsWith("concat-crash-") }
            assertEquals(1, crashFiles.size)
            val text = file!!.readText()
            assertTrue(text.contains("first"))
            assertTrue(text.contains("second"))
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun anUnwritableFolderIsNotAFatalMistake() {
        val folder = File("/proc/aurora-cannot-exist-here/logs")
        assertNull(CrashLog.write(folder, "main", RuntimeException("died"), "0.2.8", 0L))
    }
}
