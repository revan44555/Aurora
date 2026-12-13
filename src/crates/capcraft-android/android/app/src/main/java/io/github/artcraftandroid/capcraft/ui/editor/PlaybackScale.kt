// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer and Concat contributors
// SPDX-FileCopyrightText: 2026 CapCraft contributors

package io.github.artcraftandroid.capcraft.ui.editor

import kotlin.math.pow

/**
 * The preview scales playback between: full, and two lighter rungs for a phone that misses its
 * deadline. Coarse rungs, like a player's own half/quarter switch, converge in one window instead
 * of many small steps.
 */
internal val PLAYBACK_RUNGS = listOf(1f, 0.7f, 0.5f)

/**
 * Good one-second windows a scale must hold before it climbs a rung, so a brief lull does not
 * flap the size.
 */
internal const val PLAYBACK_GOOD_WINDOWS = 2

/**
 * The rung a climb would enter is cheaper to measure than to try: pixels, and with them the GPU's
 * compositing and the readback, grow with the square of the scale, so the window's render time is
 * projected onto the target rung before the preview is allowed to climb into it. A device that
 * renders half scale in nineteen milliseconds would need roughly seventy-six at full - refusing
 * that climb is what keeps the phone from flapping between a good half scale and a full scale it
 * can only stutter through. The projection deliberately overstates: decode and fixed costs do not
 * shrink with the pixels, so a refused climb costs a little sharpness, while a permitted one costs
 * visible dropped frames.
 */
private const val CLIMB_BUDGET_SHARE = 0.60

/**
 * Where a window's render time counts as pressure and the scale drops, and where a projected
 * climb may land: the gap between the two shares is the hysteresis, so a scale sitting between
 * them holds instead of stepping every window.
 */
private const val DROP_BUDGET_SHARE = 0.90

/** The share of rendered frames over the deadline that alone counts as pressure. */
private const val DROP_OVER_BUDGET_RATIO = 0.25

/**
 * The share of a window's frames that were skipped that alone counts as pressure. A skipped frame
 * is a deadline the render time did not show: the presenter could not have the next picture ready
 * in time, so the render average stayed under the budget while the picture still stuttered.
 */
private const val DROP_SKIP_RATIO = 0.10

/**
 * The share of the budget a projected climb must fit in. Wider than [DROP_BUDGET_SHARE] on purpose:
 * the projection carries the render part only, and the rung a climb enters also pays its decode, its
 * garbage collection and the bitmap copy. The logged full-scale windows ran 29-35 ms against a 28.6 ms
 * projection; keeping the projection under this share leaves those costs their room.
 */
private const val CLIMB_PROJECTED_SHARE = 0.70

/**
 * How long a rung a pressure drop came from refuses re-climbs: conditions that broke the deadline
 * once, thermal or content, rarely clear in the next two seconds, and each failed visit to the
 * rung is a second of stutter the person editing watches. A rung that keeps failing doubles this,
 * up to [CLIMB_COOLDOWN_MAX_DOUBLINGS] times: the logs showed the same rung re-entered every thirty
 * seconds and dropped again each time, which the person saw as quality coming and going.
 */
private const val CLIMB_COOLDOWN_MS = 30_000L

/** How many times a repeated failure may double [CLIMB_COOLDOWN_MS]: thirty, sixty, 120, then 240 seconds. */
private const val CLIMB_COOLDOWN_MAX_DOUBLINGS = 3

/** The rung directly under [scale]: the gentle step a proven descent or a new session starts from. */
internal fun rungDown(scale: Float): Float =
    PLAYBACK_RUNGS.firstOrNull { it < scale - 0.001f } ?: scale

/** The lowest rung under [scale]: where a pressure drop lands, one decisive step, not two stuttering ones. */
internal fun rungFloor(scale: Float): Float =
    PLAYBACK_RUNGS.lastOrNull { it < scale - 0.001f } ?: scale

/** The rung directly over [scale]: where a proven climb lands, never two rungs at once. */
internal fun rungUp(scale: Float): Float =
    PLAYBACK_RUNGS.lastOrNull { it > scale + 0.001f } ?: scale

/**
 * The scale playback starts from: one rung under where the last session landed. The first second
 * of playback already pays the decoder's warm-up, and the measured value behind [persisted] was
 * proven on whatever clip played then, not this one - starting one rung down lets the first
 * window hold the deadline and climb back on evidence, instead of paying for the climb with the
 * frames a person is most likely to notice. A persisted value outside the rungs was never
 * measured, so it is trusted with the floor instead of a step from it.
 */
internal fun playbackStartScale(persisted: Float): Float =
    if (persisted in PLAYBACK_RUNGS.last()..PLAYBACK_RUNGS.first()) rungDown(persisted)
    else PLAYBACK_RUNGS.last()

/** One window's decision: the scale to render in, and why a climb was refused, for the diagnostics. */
internal data class ScaleDecision(val scale: Float, val blockedClimb: String? = null)

/**
 * Decides the playback preview's scale one second at a time, from what each window measured.
 *
 * A window over its budget drops the scale at once, landing two rungs down because a device that
 * missed at full scale usually misses at three-quarters too, and one decisive window beats two
 * stuttering ones. A window under budget accumulates good windows, and only then may the scale
 * climb one rung - and only if the climb's projected cost fits the budget and the rung's cooldown
 * has expired. Dropping is coarse and immediate; climbing is gradual and proven. That asymmetry
 * is the point: the cost of dropping too far is a soft picture, the cost of climbing too soon is
 * dropped frames.
 */
internal class PlaybackScaleGovernor {
    private var goodWindows = 0
    private val climbBlockedUntilMs = HashMap<Float, Long>()

    /** How many pressure drops each rung has taken: the failed visits that double its cooldown. */
    private val dropCounts = HashMap<Float, Int>()

    /**
     * Set when a playback starts - a new clip, a resumed play, a rebuilt picture - and after every
     * scale change: the window that follows pays for the decoder's warm-up and for the frames a new
     * size must decode anew, so its reading says what the change cost, not what the scale costs.
     * The window is skipped rather than judged; the one after it decides.
     */
    private var settling = false

    /** A playback starts over: its good windows are its own, and its first window settles. */
    fun startPlayback() {
        settling = true
        goodWindows = 0
    }

    fun nextScale(
        scale: Float,
        averageRenderMs: Double,
        overBudgetRatio: Double,
        skippedFrames: Long,
        displayedFrames: Long,
        budgetMs: Double,
        nowMs: Long,
    ): ScaleDecision {
        if (settling) {
            settling = false
            goodWindows = 0
            return ScaleDecision(scale)
        }
        val active = displayedFrames > 0 || overBudgetRatio >= DROP_OVER_BUDGET_RATIO
        val framesSeen = displayedFrames + skippedFrames
        val skipping = framesSeen > 0 && skippedFrames.toDouble() >= framesSeen * DROP_SKIP_RATIO
        val drops = active && (
            overBudgetRatio >= DROP_OVER_BUDGET_RATIO ||
                averageRenderMs > budgetMs * DROP_BUDGET_SHARE ||
                skipping
        )
        val mayClimb = active && overBudgetRatio == 0.0 &&
            averageRenderMs < budgetMs * CLIMB_BUDGET_SHARE && skippedFrames <= displayedFrames / 8
        return when {
            drops -> {
                val target = rungFloor(scale)
                if (target < scale) {
                    val dropCount = (dropCounts[scale] ?: 0) + 1
                    dropCounts[scale] = dropCount
                    val doublings = minOf(dropCount - 1, CLIMB_COOLDOWN_MAX_DOUBLINGS)
                    climbBlockedUntilMs[scale] = nowMs + (CLIMB_COOLDOWN_MS shl doublings)
                    settling = true
                }
                goodWindows = 0
                ScaleDecision(target)
            }
            mayClimb -> {
                goodWindows += 1
                if (goodWindows < PLAYBACK_GOOD_WINDOWS) return ScaleDecision(scale)
                val target = rungUp(scale)
                if (target <= scale) return ScaleDecision(scale)
                val projectedMs = averageRenderMs * ((target / scale).toDouble()).pow(2)
                val blockedUntil = climbBlockedUntilMs[target] ?: 0L
                val blocked = when {
                    projectedMs > budgetMs * CLIMB_PROJECTED_SHARE ->
                        "projected_render_ms=%.1f over the climb budget %.1f".format(
                            java.util.Locale.US, projectedMs, budgetMs * CLIMB_PROJECTED_SHARE,
                        )
                    nowMs < blockedUntil -> "cooldown for %.0f ms more".format(
                        java.util.Locale.US, (blockedUntil - nowMs).toDouble(),
                    )
                    else -> null
                }
                if (blocked == null) {
                    goodWindows = 0
                    settling = true
                    ScaleDecision(target)
                } else {
                    ScaleDecision(scale, blocked)
                }
            }
            else -> ScaleDecision(scale)
        }
    }
}
