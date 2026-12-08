package io.github.artcraftandroid.capcraft.engine

import org.junit.Assert.assertEquals
import org.junit.Test

class EngineSmokeTest {
    @Test
    fun theClockShowsMinutesSecondsAndThenHours() {
        assertEquals("00:00", clock(0))
        assertEquals("00:07", clock(7_000_000))
        assertEquals("01:05", clock(65_000_000))
        assertEquals("01:02:03", clock(3_723_000_000))
        assertEquals("02:00:00", clock(7_200_000_000))
    }

    @Test
    fun theClockNeverRunsBackwardsForNegativeTime() {
        assertEquals("00:00", clock(-1))
    }

    @Test
    fun clipLabelsShowOneDecimalSeconds() {
        assertEquals("0.0s", seconds1(0))
        assertEquals("3.2s", seconds1(3_200_000))
        assertEquals("14.5s", seconds1(14_467_007))
    }

    @Test
    fun anEngineMessageReachesTheUserWhole() {
        assertEquals("the file could not be read", RuntimeException("the file could not be read").userMessage)
    }

    @Test
    fun aNamelessOrJavaishFailureFallsBackToThePlainMessage() {
        assertEquals("Something went wrong.", RuntimeException().userMessage)
        assertEquals("Something went wrong.", RuntimeException("NullPointerException somewhere").userMessage)
        assertEquals("Something went wrong.", RuntimeException("   ").userMessage)
    }
}
