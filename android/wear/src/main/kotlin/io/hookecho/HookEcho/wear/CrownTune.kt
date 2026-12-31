package io.hookecho.HookEcho.wear

import android.view.HapticFeedbackConstants
import android.view.View
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.hypot

/** How much the crown buzzes. */
enum class CrownHaptics(val label: String) {
    Off("Off"),
    Normal("Normal"),
    Strong("Strong");

    companion object {
        fun saved(name: String?) = entries.firstOrNull { it.name == name } ?: Normal
    }
}

/** How the crown behaves. */
data class CrownTuning(
    /** 0 low, 1 normal, 2 high. */
    val sensitivity: Int = 1,
    /** How long the gesture waits for the next stroke: 0 quick, 1 normal, 2 slow. */
    val reversal: Int = 1,
    val haptics: CrownHaptics = CrownHaptics.Normal,
    /** A finger along the screen's rim turns the crown. */
    val rim: Boolean = false,
    /**
     * Rocking the crown clockwise, back, clockwise selects ([CrownGesture]). Off, every turn moves
     * something at once; on, the first turn after a rest waits to see whether it is the gesture.
     */
    val gesture: Boolean = false,
) {
    val gain: Float get() = GAINS[sensitivity.coerceIn(GAINS.indices)]
    val window: Long get() = WINDOWS[reversal.coerceIn(WINDOWS.indices)]

    companion object {
        /**
         * A tuning saved before the gesture was a choice, when it was always on. Whoever had fitted
         * the crown to their hand keeps the gesture they fitted; nobody else had asked for it.
         */
        fun before(sensitivity: Int, reversal: Int) = sensitivity != 1 || reversal != 1

        val GAINS = listOf(0.65f, 1f, 1.5f)
        val GAIN_NAMES = listOf("Low", "Normal", "High")
        /** Every one is under the rest the gesture needs before it ([CrownGesture.REST]). */
        val WINDOWS = listOf(260L, CrownGesture.WINDOW, 500L)
        val WINDOW_NAMES = listOf("Quick", "Normal", "Slow")
    }
}

/** The tuning in force: the saved one, or the one being tried on the calibration screen. */
internal object CrownTune {
    @Volatile var now = CrownTuning()
}

/** A crown buzz of the kind [constant], as strong as the person chose. */
internal fun View.crownBuzz(constant: Int) {
    val feel = when (CrownTune.now.haptics) {
        CrownHaptics.Off -> return
        CrownHaptics.Normal -> constant
        CrownHaptics.Strong -> when (constant) {
            HapticFeedbackConstants.CLOCK_TICK, HapticFeedbackConstants.KEYBOARD_TAP -> HapticFeedbackConstants.VIRTUAL_KEY
            else -> HapticFeedbackConstants.LONG_PRESS
        }
    }
    performHapticFeedback(feel)
}

/**
 * The crown by touch: a finger drawn along the rim turns it, clockwise for clockwise. It feeds the
 * same stream as the crown, so whatever the crown can do, this can.
 *
 * A tap, a swipe across the screen and a drag that starts further in are all left alone: the turn
 * is only taken once the finger has started on the rim and gone [SLOP] around it.
 */
internal class RimCrown {
    private var tracking = false
    private var angle = 0.0
    private var travel = 0.0
    private var startR = 0.0

    /** The turn has been taken: the screen underneath should not see the rest of this touch. */
    var claimed = false
        private set

    fun down(x: Float, y: Float, width: Int, height: Int) {
        claimed = false
        travel = 0.0
        val radius = minOf(width, height) / 2.0
        startR = r(x, y, width, height)
        tracking = radius > 0 && startR in radius * INNER..radius * 1.05
        angle = at(x, y, width, height)
    }

    /** Crown travel for this move (0 while undecided), or null when the touch is not a turn. */
    fun move(x: Float, y: Float, width: Int, height: Int): Float? {
        if (!tracking) return null
        val radius = minOf(width, height) / 2.0
        val here = r(x, y, width, height)
        // In from the rim: before the claim it is a swipe, after it the finger has wandered off.
        if (here < radius * if (claimed) OUT else INNER - 0.06) {
            tracking = false
            return if (claimed) 0f else null
        }
        val next = at(x, y, width, height)
        var d = next - angle
        if (d > PI) d -= 2 * PI
        if (d < -PI) d += 2 * PI
        angle = next
        if (claimed) return (d * PX_PER_RADIAN).toFloat()
        travel += d
        if (abs(travel) < SLOP || abs(travel) * radius < abs(here - startR)) return 0f
        claimed = true
        return (travel * PX_PER_RADIAN).toFloat()
    }

    fun end() {
        tracking = false
        claimed = false
    }

    private fun r(x: Float, y: Float, w: Int, h: Int) = hypot(x - w / 2.0, y - h / 2.0)
    private fun at(x: Float, y: Float, w: Int, h: Int) = atan2(y - h / 2.0, x - w / 2.0)

    companion object {
        /** The rim: the outer fifth of the radius. */
        const val INNER = 0.80
        /** A turn under way may drift this far in before it lets go. */
        const val OUT = 0.55
        /** About five degrees. */
        const val SLOP = 0.09
        /** Once round is about 600 px of crown travel. */
        const val PX_PER_RADIAN = 95.0
    }
}

/** One try at the gesture, in raw crown travel: each stroke's size, and its longest wait. */
internal data class CrownTry(val strokes: List<Float>, val slowest: Long) {
    /** Clockwise, back, clockwise, and nothing else. */
    val shaped get() = strokes.size == 3 && strokes[0] > 0
}

/** Watches practice turns and says which settings would fit them. */
internal class CrownPractice {
    private val strokes = mutableListOf<Float>()
    private var last = Long.MIN_VALUE / 2
    private var slowest = 0L
    val tries = mutableListOf<CrownTry>()

    fun feed(px: Float, now: Long) {
        if (!px.isFinite() || px == 0f) return
        if (now - last >= CrownGesture.REST) finish()
        else if (strokes.isNotEmpty()) slowest = maxOf(slowest, now - last)
        last = now
        if (strokes.isNotEmpty() && strokes.last() > 0 == px > 0) strokes[strokes.lastIndex] += px
        else strokes += px
    }

    /** End the try under way. */
    fun finish() {
        if (strokes.isNotEmpty()) tries += CrownTry(strokes.toList(), slowest)
        strokes.clear()
        slowest = 0
    }

    /**
     * The settings that recognise every well-shaped try, or null until there are [NEEDED] of them.
     * It keeps [from]'s own where they already do.
     */
    fun suggestion(from: CrownTuning): CrownTuning? {
        val good = tries.filter { it.shaped }.takeLast(NEEDED)
        if (good.size < NEEDED) return null
        fun fits(t: CrownTuning) = good.count { recognised(it, t) }
        val choices = listOf(from) + CrownTuning.WINDOWS.indices.flatMap { w ->
            CrownTuning.GAINS.indices.map { from.copy(sensitivity = it, reversal = w) }
        }.sortedBy { abs(it.sensitivity - 1) + abs(it.reversal - 1) }
        // The first of the best: what is set now, then the closest to normal.
        return choices.maxByOrNull(::fits)?.takeIf { fits(it) == good.size }
    }

    private fun recognised(t: CrownTry, tuning: CrownTuning): Boolean {
        val (a, b, c) = t.strokes.map { abs(it) * tuning.gain }
        // A tenth to spare, so a suggestion is not one that only just works.
        return t.slowest * 1.1 < tuning.window && listOf(a, b).all { it in CrownGesture.MIN * 1.1f..CrownGesture.MAX / 1.1f } &&
            c <= CrownGesture.MAX
    }

    companion object {
        const val NEEDED = 3
    }
}
