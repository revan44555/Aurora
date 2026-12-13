// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer and Concat contributors
// SPDX-FileCopyrightText: 2026 CapCraft contributors

package io.github.artcraftandroid.capcraft.ui.editor

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The governor's scenarios come from a physical low-end device's log (Adreno 610, one 14 s clip,
 * 60 Hz): half scale rendered a window in 15.8-19.4 ms, full scale needed 54-99 ms, and the
 * governor of the day climbed into full scale every few seconds and dropped back out - six flaps
 * in seventy seconds, each landing as a 6-15 fps window the person editing watched.
 */
class PlaybackScaleGovernorTest {
    private val budgetMs = 33.333
    private val governor = PlaybackScaleGovernor()

    private fun window(
        scale: Float,
        averageRenderMs: Double,
        nowMs: Long,
        overBudgetRatio: Double = 0.0,
        skipped: Long = 0,
        frames: Long = 30,
    ) = governor.nextScale(scale, averageRenderMs, overBudgetRatio, skipped, frames, budgetMs, nowMs)

    @Test
    fun aClimbWhoseProjectedCostExceedsTheBudgetIsRefused() {
        // The device from the log: half scale holds its deadline comfortably, but full scale
        // measured four times that. The old governor compared the half-scale time with the
        // budget and climbed every second window; the projection refuses the climb before the
        // frames pay for it.
        val first = window(0.5f, 19.4, nowMs = 1_000)
        assertEquals(0.5f, first.scale, 0.001f)
        assertNull(first.blockedClimb)
        val second = window(0.5f, 19.4, nowMs = 2_000)
        assertEquals(0.5f, second.scale, 0.001f)
        assertTrue(second.blockedClimb.orEmpty().startsWith("projected_render_ms"))
        val third = window(0.5f, 19.4, nowMs = 3_000)
        assertEquals(0.5f, third.scale, 0.001f)
        assertNotNull(third.blockedClimb)
    }

    @Test
    fun aClimbLandsOnTheNearestRungAfterTwoGoodWindows() {
        // A device with real headroom: five milliseconds at half scale projects to under ten at
        // three-quarters, so the second good window climbs there, and the next rung after that.
        window(0.5f, 5.0, nowMs = 1_000)
        val first = window(0.5f, 5.0, nowMs = 2_000)
        assertEquals(0.7f, first.scale, 0.001f)
        assertNull(first.blockedClimb)
        // The climb's own window settles, then two good windows are needed again.
        assertEquals(0.7f, window(0.7f, 9.0, nowMs = 3_000).scale, 0.001f)
        window(0.7f, 9.0, nowMs = 4_000)
        val second = window(0.7f, 9.0, nowMs = 5_000)
        assertEquals(1.0f, second.scale, 0.001f)
    }

    @Test
    fun theFirstWindowOfAPlaybackSettlesBeforeItCanDrop() {
        // The first window carries the decoder's warm-up and the first catch-up decodes: a pressure
        // reading there is the start's cost, not the scale's, so the second window is the one judged.
        governor.startPlayback()
        assertEquals(1.0f, window(1.0f, 57.0, nowMs = 1_000, overBudgetRatio = 0.75).scale, 0.001f)
        assertEquals(0.5f, window(1.0f, 57.0, nowMs = 2_000, overBudgetRatio = 0.75).scale, 0.001f)
    }

    @Test
    fun aNewPlaybackStartsItsGoodWindowsAgain() {
        window(0.5f, 5.0, nowMs = 1_000)
        governor.startPlayback()
        // The earlier good window does not count: the settling window and two more are needed.
        assertEquals(0.5f, window(0.5f, 5.0, nowMs = 2_000).scale, 0.001f)
        assertEquals(0.5f, window(0.5f, 5.0, nowMs = 3_000).scale, 0.001f)
        assertEquals(0.7f, window(0.5f, 5.0, nowMs = 4_000).scale, 0.001f)
    }

    @Test
    fun pressureDropsToTheFloorAndArmsTheRungItLeft() {
        // Full scale at fifty-seven milliseconds, the log's worst sustained window: the drop is
        // one coarse step to the floor, and the rung it left goes on cooldown.
        val dropped = window(1.0f, 57.0, nowMs = 10_000, overBudgetRatio = 0.75)
        assertEquals(0.5f, dropped.scale, 0.001f)
        assertNull(dropped.blockedClimb)
    }

    @Test
    fun aDroppedRungRefusesReclimbsUntilItsCooldownExpires() {
        window(1.0f, 57.0, nowMs = 10_000, overBudgetRatio = 0.75)
        // On the log's device the projection alone holds the floor: nineteen milliseconds at
        // half scale projects to thirty-eight at three-quarters, over the budget, so the climb
        // is refused with the projection named.
        // The window after the drop settles, so the two good windows and the climb come after it.
        window(0.5f, 19.4, nowMs = 11_000)
        window(0.5f, 19.4, nowMs = 12_000)
        val refused = window(0.5f, 19.4, nowMs = 13_000)
        assertEquals(0.5f, refused.scale, 0.001f)
        assertTrue(refused.blockedClimb.orEmpty().startsWith("projected_render_ms"))

        // A cheaper device climbs to three-quarters freely, and then the cooldown - not the
        // projection - is what keeps full scale out until its thirty seconds are spent.
        val cheap = PlaybackScaleGovernor()
        cheap.nextScale(1.0f, 57.0, 0.75, 0, 30, budgetMs, 10_000)
        cheap.nextScale(0.5f, 4.0, 0.0, 0, 30, budgetMs, 11_000)
        cheap.nextScale(0.5f, 4.0, 0.0, 0, 30, budgetMs, 12_000)
        val climbed = cheap.nextScale(0.5f, 4.0, 0.0, 0, 30, budgetMs, 13_000)
        assertEquals(0.7f, climbed.scale, 0.001f)
        cheap.nextScale(0.7f, 8.0, 0.0, 0, 30, budgetMs, 14_000)
        cheap.nextScale(0.7f, 8.0, 0.0, 0, 30, budgetMs, 15_000)
        val held = cheap.nextScale(0.7f, 8.0, 0.0, 0, 30, budgetMs, 16_000)
        assertEquals(0.7f, held.scale, 0.001f)
        assertTrue(held.blockedClimb.orEmpty().startsWith("cooldown"))
        val released = cheap.nextScale(0.7f, 8.0, 0.0, 0, 30, budgetMs, 45_000)
        assertEquals(1.0f, released.scale, 0.001f)
    }

    @Test
    fun theStartScaleIsOneRungUnderWhereTheLastSessionLanded() {
        assertEquals(0.7f, playbackStartScale(1.0f), 0.001f)
        assertEquals(0.5f, playbackStartScale(0.7f), 0.001f)
        assertEquals(0.5f, playbackStartScale(0.5f), 0.001f)
        assertEquals(0.5f, playbackStartScale(1.4f), 0.001f)
        assertEquals(0.5f, playbackStartScale(0.1f), 0.001f)
    }

    @Test
    fun oneGoodWindowDoesNotClimbAndAMiddlingOrSkippedWindowHolds() {
        assertEquals(0.5f, window(0.5f, 5.0, nowMs = 1_000).scale, 0.001f)
        // Twenty-eight milliseconds is under the drop threshold and over the climb one: the
        // scale holds instead of stepping every window.
        assertEquals(1.0f, window(1.0f, 28.0, nowMs = 1_000, overBudgetRatio = 0.10).scale, 0.001f)
        // Skipped frames veto a climb even when the render time is cheap.
        assertEquals(0.5f, window(0.5f, 5.0, nowMs = 2_000, skipped = 8).scale, 0.001f)
    }

    @Test
    fun aProjectionThatLeavesNoRoomForTheRungsOtherCostsIsRefused() {
        // Twelve point eight milliseconds at half scale projects to 25.1 at three-quarters: under
        // the old share of the budget, over the 70% one, which leaves room for the decode, the
        // garbage collection and the bitmap copy that the render projection does not carry.
        window(0.5f, 12.8, nowMs = 1_000)
        val refused = window(0.5f, 12.8, nowMs = 2_000)
        assertEquals(0.5f, refused.scale, 0.001f)
        assertTrue(refused.blockedClimb.orEmpty().startsWith("projected_render_ms"))
    }

    @Test
    fun aProjectionInsideTheClimbShareStillLands() {
        // Eleven point five projects to 22.5, under 70% of the budget: the climb is allowed.
        window(0.5f, 11.5, nowMs = 1_000)
        assertEquals(0.7f, window(0.5f, 11.5, nowMs = 2_000).scale, 0.001f)
    }

    @Test
    fun aRungThatKeepsFailingDoublesItsCooldown() {
        // The first drop from three-quarters arms thirty seconds; the second, after a climb back,
        // arms sixty. At seventy seconds the first cooldown would have expired and the second has
        // not: the climb must still be refused, and it lands only once sixty seconds have passed.
        window(0.5f, 5.0, nowMs = 1_000)
        assertEquals(0.7f, window(0.5f, 5.0, nowMs = 2_000).scale, 0.001f)
        window(0.7f, 9.0, nowMs = 3_000)
        assertEquals(0.5f, window(0.7f, 40.0, nowMs = 4_000, overBudgetRatio = 0.5).scale, 0.001f)
        window(0.5f, 5.0, nowMs = 5_000)
        window(0.5f, 5.0, nowMs = 6_000)
        window(0.5f, 5.0, nowMs = 7_000)
        assertEquals(0.7f, window(0.5f, 5.0, nowMs = 35_000).scale, 0.001f)
        window(0.7f, 9.0, nowMs = 36_000)
        assertEquals(0.5f, window(0.7f, 40.0, nowMs = 37_000, overBudgetRatio = 0.5).scale, 0.001f)
        window(0.5f, 5.0, nowMs = 38_000)
        window(0.5f, 5.0, nowMs = 39_000)
        window(0.5f, 5.0, nowMs = 40_000)
        val atSeventySeconds = window(0.5f, 5.0, nowMs = 70_000)
        assertEquals(0.5f, atSeventySeconds.scale, 0.001f)
        assertTrue(atSeventySeconds.blockedClimb.orEmpty().startsWith("cooldown"))
        assertEquals(0.7f, window(0.5f, 5.0, nowMs = 98_000).scale, 0.001f)
    }

    @Test
    fun skippedFramesDropTheScaleEvenWhenTheRenderIsCheap() {
        // Six of thirty-six frames skipped is over a tenth: the render average stayed at eight
        // milliseconds, but the picture stuttered, and that is pressure too.
        assertEquals(0.5f, window(0.7f, 8.0, nowMs = 1_000, skipped = 6).scale, 0.001f)
    }

    @Test
    fun aFewSkippedFramesHoldTheScale() {
        // Two of thirty-two is under a tenth and under the climb's veto: the scale holds.
        assertEquals(0.7f, window(0.7f, 8.0, nowMs = 1_000, skipped = 2).scale, 0.001f)
    }
}
