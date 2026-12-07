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
            val first = Media.reserveDestination(directory, "clip.mp4")
            assertFalse("reservation must not create the final media file", first.first.exists())
            assertTrue("reservation marker must exist while the copy is in progress", first.second.isFile)

            val second = Media.reserveDestination(directory, "clip.mp4")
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

}
