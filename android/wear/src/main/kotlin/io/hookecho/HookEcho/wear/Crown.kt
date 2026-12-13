package io.hookecho.HookEcho.wear

import android.view.HapticFeedbackConstants
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.rotary.onRotaryScrollEvent
import androidx.compose.ui.platform.LocalView
import androidx.wear.compose.foundation.lazy.ScalingLazyListState
import kotlinx.coroutines.launch

/**
 * Turns the crown's pixel stream into whole steps: one step each [stepPx] turned, the remainder
 * kept for the next turn so slow turns still step. Positive is clockwise (down a list, later in
 * time, zoom out on the map's old convention: callers pick the sign).
 */
class CrownSteps(private val stepPx: Float) {
    private var acc = 0f

    /** Feed [px] of rotation; the whole steps it completes (negative for anticlockwise). */
    fun feed(px: Float): Int {
        // A change of direction drops what was left over the other way, so a reversal answers at once.
        if (acc != 0f && Math.signum(px) != Math.signum(acc)) acc = 0f
        acc += px
        val n = (acc / stepPx).toInt()
        acc -= n * stepPx
        return n
    }

    fun reset() {
        acc = 0f
    }
}

/** A light tick under the finger: the crown's detent, felt when a step lands. */
@Composable
fun rememberTick(): () -> Unit {
    val view = LocalView.current
    return remember(view) { { view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK) } }
}

/**
 * Crown scrolling for a scaling list: the list follows the crown pixel for pixel, with a tick each
 * item's height turned, and focus taken on entry so the crown reaches this screen and not the one
 * under it.
 */
@Composable
fun Modifier.crownScroll(list: ScalingLazyListState): Modifier {
    val scope = rememberCoroutineScope()
    val focus = remember { FocusRequester() }
    val tick = rememberTick()
    val steps = remember { CrownSteps(LIST_TICK_PX) }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    return this
        .onRotaryScrollEvent { e ->
            if (steps.feed(e.verticalScrollPixels) != 0) tick()
            scope.launch { list.scrollBy(e.verticalScrollPixels) }
            true
        }
        .focusRequester(focus)
        .focusable()
}

/**
 * The crown as discrete steps (frames of a loop, choices in a list): [onStep] gets ±1 per
 * [stepPx] turned, with a tick each.
 */
@Composable
fun Modifier.crownSteps(stepPx: Float, enabled: Boolean = true, onStep: (Int) -> Unit): Modifier {
    val tick = rememberTick()
    val steps = remember(stepPx) { CrownSteps(stepPx) }
    return onRotaryScrollEvent { e ->
        if (!enabled) return@onRotaryScrollEvent false
        val n = steps.feed(e.verticalScrollPixels)
        if (n != 0) {
            tick()
            onStep(n)
        }
        true
    }
}

/** Crown travel for one list tick: about a chip's height. */
const val LIST_TICK_PX = 52f

/** Crown travel for one loop frame. */
const val FRAME_STEP_PX = 70f
