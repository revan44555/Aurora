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
            marker.setLastModified(System.currentTimeMillis() - 25L * 60 * 60 * 1000)

            Media.reserveDestination(directory, "next.mp4", "content://provider/next")

            assertEquals(
                listOf("content://provider/recovered"),
                project.resolve(Media.IMPORTED).readLines(),
            )
            assertFalse("recovered marker should be removed after index repair", marker.exists())
        } finally {
            project.deleteRecursively()
        }
    }

}
