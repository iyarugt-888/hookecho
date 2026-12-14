package io.hookecho.HookEcho.wear

import android.view.HapticFeedbackConstants
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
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
 * Where the crown goes. The activity hands every crown turn here ([MapActivity]'s
 * `dispatchGenericMotionEvent`) and the screen on top takes it: no Compose focus involved, so a
 * list scrolls the moment it shows, whatever holds focus (focus requests can fail quietly while a
 * screen is still being attached, which left the settings deaf to the crown).
 */
object CrownBus {
    private val handlers = ArrayList<(Float) -> Unit>()

    /** Give [px] of crown travel (positive clockwise) to the newest handler; false when none. */
    fun dispatch(px: Float): Boolean {
        val h = synchronized(handlers) { handlers.lastOrNull() } ?: return false
        h(px)
        return true
    }

    fun push(h: (Float) -> Unit) = synchronized(handlers) { handlers += h }

    fun remove(h: (Float) -> Unit) = synchronized(handlers) { handlers.remove(h) }
}

/** Take the crown while this is composed: [onPx] gets each turn (latest lambda, so state is current). */
@Composable
fun CrownInput(onPx: (Float) -> Unit) {
    val latest by rememberUpdatedState(onPx)
    DisposableEffect(Unit) {
        val h: (Float) -> Unit = { latest(it) }
        CrownBus.push(h)
        onDispose { CrownBus.remove(h) }
    }
}

/** Crown scrolling for a scaling list: it follows the crown pixel for pixel, a tick an item. */
@Composable
fun CrownScroll(list: ScalingLazyListState) {
    val scope = rememberCoroutineScope()
    val tick = rememberTick()
    val steps = remember { CrownSteps(LIST_TICK_PX) }
    CrownInput { px ->
        if (steps.feed(px) != 0) tick()
        scope.launch { list.scrollBy(px) }
    }
}

/** Crown travel for one list tick: about a chip's height. */
const val LIST_TICK_PX = 52f

/** Crown travel for one loop frame. */
const val FRAME_STEP_PX = 70f
