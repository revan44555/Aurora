package io.github.artcraftandroid.capcraft.engine

import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MediaImportStorageTest {
    @Test
    fun destinationReservationsDoNotExposePartialFinalFiles() {
        val directory = Files.createTempDirectory("aurora-import-reservation").toFile()
        try {
            val first = Media.reserveDestination(directory, "clip.mp4", "content://provider/clip")
            assertFalse("reservation must not create the final media file", first.first.exists())
            assertTrue("reservation marker must exist while the copy is in progress", first.second.isFile)

            val second = Media.reserveDestination(directory, "clip.mp4", "content://provider/clip-2")
            assertEquals("clip (1).mp4", second.first.name)
            assertFalse(second.first.exists())
            assertTrue(second.second.isFile)

            first.second.delete()
            second.second.delete()
        } finally {
            directory.deleteRecursively()
        }
    }

    @Test
    fun unsafeProviderNamesAreReducedToSafeSingleFileNames() {
        assertEquals("unsafe_path.mp4", Media.safeName("unsafe/path.mp4"))
        assertEquals("media", Media.safeName("   "))
        assertTrue(Media.safeName("a".repeat(120)).length <= 80)
    }
    @Test
    fun atomicProjectIndexRollbackRemovesOnlyTheNewestMatchingEntries() {
        val directory = Files.createTempDirectory("aurora-import-index").toFile()
        try {
            Media.appendImportedUris(
                directory.absolutePath,
                listOf("content://provider/clip-a"),
            )
            Media.appendImportedUris(
                directory.absolutePath,
                listOf("content://provider/clip-a", "content://provider/clip-b"),
            )
            assertEquals(
                listOf("content://provider/clip-a", "content://provider/clip-a", "content://provider/clip-b"),
                directory.resolve(Media.IMPORTED).readLines(),
            )

            Media.removeImportedUris(
                directory.absolutePath,
                listOf("content://provider/clip-a", "content://provider/clip-b"),
            )
            assertEquals(
                listOf("content://provider/clip-a"),
                directory.resolve(Media.IMPORTED).readLines(),
            )
        } finally {
            directory.deleteRecursively()
        }
    }

    @Test
    fun staleCommittedReservationRepairsTheProjectIndex() {
        val project = Files.createTempDirectory("aurora-import-recovery").toFile()
        val directory = project.resolve("media").apply { mkdirs() }
        try {
            val finalFile = directory.resolve("recovered.mp4")
            finalFile.writeText("committed-media")
            val marker = directory.resolve(".recovered.mp4.aurora-importing")
            marker.writeText("content://provider/recovered")
            marker.setLastModified(System.currentTimeMillis() - 61_000L)

            // Reading the project import index must perform recovery;
            // another media import must not be required to repair committed media.
            assertEquals(
                setOf("content://provider/recovered"),
                Media.imported(project.absolutePath),
            )

            assertEquals(
                listOf("content://provider/recovered"),
                project.resolve(Media.IMPORTED).readLines(),
            )
            assertFalse("recovered marker should be removed after index repair", marker.exists())
        } finally {
            project.deleteRecursively()
        }
    }


    @Test
    fun staleReservationWithoutCommittedFileIsCleanedAfterTheHeartbeatLease() {
        val project = Files.createTempDirectory("aurora-import-abandoned").toFile()
        val directory = project.resolve("media").apply { mkdirs() }
        try {
            val marker = directory.resolve(".abandoned.mp4.aurora-importing")
            marker.writeText("content://provider/abandoned")
            marker.setLastModified(System.currentTimeMillis() - 61_000L)

            assertTrue(Media.imported(project.absolutePath).isEmpty())
            assertFalse("expired reservation marker should be removed", marker.exists())
            assertFalse("recovery must not invent a final media file", directory.resolve("abandoned.mp4").exists())
        } finally {
            project.deleteRecursively()
        }
    }

    @Test
    fun zeroProgressProviderReadFallsBackToOneByteInsteadOfSpinning() {
        val content = byteArrayOf(0, 1, 2)
        var offset = 0
        var firstBulkRead = true
        val input = object : java.io.InputStream() {
            override fun read(): Int =
                if (offset >= content.size) -1 else content[offset++].toInt() and 0xff

            override fun read(buffer: ByteArray, start: Int, length: Int): Int {
                if (firstBulkRead) {
                    firstBulkRead = false
                    return 0
                }
                if (offset >= content.size) return -1
                val count = minOf(length, content.size - offset)
                content.copyInto(buffer, start, offset, offset + count)
                offset += count
                return count
            }
        }
        val buffer = ByteArray(8)

        assertEquals(1, Media.readProgress(input, buffer))
        assertEquals(0, buffer[0].toInt() and 0xff)
        assertEquals(2, Media.readProgress(input, buffer))
        assertTrue(byteArrayOf(1, 2).contentEquals(buffer.copyOf(2)))
        assertEquals(-1, Media.readProgress(input, buffer))
    }

    @Test
    fun boundedCaptionReadAcceptsTheExactLimit() {
        val content = ByteArray(1024) { (it % 251).toByte() }
        val actual = content.inputStream().use { Media.readBoundedBytes(it, content.size) }
        assertTrue(content.contentEquals(actual))
    }

    @Test
    fun boundedCaptionReadRejectsOversizedInputAfterOnlyOneExtraByte() {
        val content = ByteArray(1024 * 1024)
        var bytesRead = 0
        val input = object : java.io.ByteArrayInputStream(content) {
            override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
                val count = super.read(buffer, offset, length)
                if (count > 0) bytesRead += count
                return count
            }

            override fun read(): Int {
                val value = super.read()
                if (value >= 0) bytesRead++
                return value
            }
        }
        try {
            Media.readBoundedBytes(input, 4096)
            throw AssertionError("Oversized input must be rejected")
        } catch (expected: IllegalArgumentException) {
            assertTrue(bytesRead <= 4097)
        }
    }

}
