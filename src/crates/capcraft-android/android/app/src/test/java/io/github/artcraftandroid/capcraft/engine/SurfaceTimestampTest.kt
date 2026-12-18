package io.github.artcraftandroid.capcraft.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class SurfaceTimestampTest {
    @Test
    fun roundsNinetyKilohertzPtsToMediaCodecMicroseconds() {
        assertEquals(11_000L, surfaceTimestampNs(1, 90_000))
    }

    @Test
    fun roundsThirtyFramesPerSecondPtsToMediaCodecMicroseconds() {
        assertEquals(33_367_000L, surfaceTimestampNs(1_001, 30_000))
    }

    @Test
    fun preservesNegativePresentationTimestamps() {
        assertEquals(-11_000L, surfaceTimestampNs(-1, 90_000))
    }

    @Test
    fun rejectsMissingOrInvalidTimebase() {
        assertThrows(IllegalArgumentException::class.java) {
            surfaceTimestampNs(1, 0)
        }
    }

    @Test
    fun rejectsNanosecondOverflow() {
        assertThrows(ArithmeticException::class.java) {
            surfaceTimestampNs(Long.MAX_VALUE, 1)
        }
    }
}
