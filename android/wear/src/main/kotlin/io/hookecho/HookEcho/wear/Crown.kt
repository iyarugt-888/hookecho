package io.hookecho.HookEcho.wear

import android.view.HapticFeedbackConstants
import androidx.compose.runtime.compositionLocalOf
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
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
    return remember(view) { { view.crownBuzz(HapticFeedbackConstants.CLOCK_TICK) } }
}

/**
 * Where the crown goes. The activity hands every crown turn here ([MapActivity]'s
 * `dispatchGenericMotionEvent`) and the screen on top takes it: no Compose focus involved, so a
 * list scrolls the moment it shows, whatever holds focus (focus requests can fail quietly while a
 * screen is still being attached, which left the settings deaf to the crown).
 */
object CrownBus {
    private val handlers = ArrayList<(Float) -> Unit>()
    private val motion = mutableMapOf<(Float) -> Unit, (PinchAction) -> Unit>()
    @Volatile private var quietUntil = 0L

    /** Give [px] of crown travel (positive clockwise) to the newest handler; false when none. */
    fun dispatch(px: Float): Boolean {
        // Just after a screen closed by the crown: the rest of that turn is swallowed, so one
        // spin closes one screen and does not run on into the screen beneath (or zoom the map).
        if (!px.isFinite() || px == 0f) return true
        if (System.nanoTime() / 1_000_000 < quietUntil) {
            quiet(180)
            return true
        }
        val h = synchronized(handlers) { handlers.lastOrNull() } ?: return false
        h(px * CrownTune.now.gain)
        return true
    }

    /** Swallow the crown for [ms]. */
    fun quiet(ms: Long = EXIT_QUIET_MS) {
        quietUntil = maxOf(quietUntil, System.nanoTime() / 1_000_000 + ms)
    }

    fun push(h: (Float) -> Unit) = synchronized(handlers) { handlers += h }

    internal fun push(h: (Float) -> Unit, pinch: (PinchAction) -> Unit) = synchronized(handlers) {
        handlers += h
        motion[h] = pinch
    }

    internal fun pinch(action: PinchAction): Boolean {
        if (action == PinchAction.Off || System.nanoTime() / 1_000_000 < quietUntil) return false
        val handler = synchronized(handlers) { handlers.lastOrNull()?.let { motion[it] } } ?: return false
        handler(action)
        return true
    }

    fun remove(h: (Float) -> Unit) = synchronized(handlers) {
        motion.remove(h)
        handlers.remove(h)
    }
}

/** Take the crown while this is composed: [onPx] gets each turn (latest lambda, so state is current). */
@Composable
fun CrownInput(
    onSelect: (() -> Unit)? = null,
    onPinch: ((PinchAction) -> Unit)? = null,
    pinchStep: Float = FRAME_STEP_PX,
    onPx: (Float) -> Unit,
) {
    val motion by rememberUpdatedState(onPinch)
    val step by rememberUpdatedState(pinchStep)
    val latest by rememberUpdatedState(onPx)
    val select by rememberUpdatedState(onSelect)
    val scope = rememberCoroutineScope()
    val view = LocalView.current
    DisposableEffect(Unit) {
        val gesture = CrownGesture { CrownTune.now.window }
        var timer: Job? = null
        val h: (Float) -> Unit = { px ->
            timer?.cancel()
            val previous = gesture.phase
            val result = if (select == null || !CrownTune.now.gesture) CrownGesture.Result(px) else gesture.feed(px, System.nanoTime() / 1_000_000)
            if (gesture.phase == 2 && previous != 2) view.crownBuzz(HapticFeedbackConstants.CLOCK_TICK)
            if (result.select) {
                CrownBus.quiet()
                view.crownBuzz(HapticFeedbackConstants.CONFIRM)
                select?.invoke()
            } else if (result.move != 0f) {
                latest(result.move)
            } else if (gesture.phase != 0) {
                timer = scope.launch {
                    delay(CrownTune.now.window)
                    val delta = gesture.expire().move
                    if (delta != 0f && view.hasWindowFocus()) latest(delta)
                }
            }
        }
        CrownBus.push(h) { action ->
            timer?.cancel()
            gesture.expire()
            if (view.hasWindowFocus()) {
                val custom = motion
                if (custom != null) custom(action)
                else when (action) {
                    PinchAction.Select -> select?.invoke()
                    PinchAction.Next -> latest(step)
                    PinchAction.Previous -> latest(-step)
                    else -> Unit
                }
            }
        }
        onDispose {
            timer?.cancel()
            CrownBus.remove(h)
        }
    }
}

internal class RowTarget {
    var action by mutableStateOf<(() -> Unit)?>(null)
}

internal val LocalTarget = compositionLocalOf<RowTarget?> { null }

@Composable
internal fun CrownAction(action: () -> Unit) {
    val target = LocalTarget.current ?: return
    val latest by rememberUpdatedState(action)
    DisposableEffect(target, action) {
        val callback: () -> Unit = { latest() }
        target.action = callback
        onDispose { if (target.action === callback) target.action = null }
    }
}

/**
 * Leaving by the crown: turning on past an end (the top of a list, a chart's first point, a
 * menu's first option) adds up here, and once [thresholdPx] has gone by, the screen closes.
 */
class EdgeExit(private val thresholdPx: Float = EXIT_PX) {
    private var acc = 0f

    /** 0 to 1: how much of the turn that leaves has been made. */
    val progress: Float get() = (acc / thresholdPx).coerceIn(0f, 1f)

    /** [px] turned past the edge; true when that makes enough to leave. */
    fun push(px: Float): Boolean {
        acc += Math.abs(px)
        if (acc < thresholdPx) return false
        acc = 0f
        return true
    }

    fun reset() {
        acc = 0f
    }
}

/** The back action, as the back button does it ([MapActivity]'s BackHandler picks the screen). */
@Composable
fun rememberBack(): () -> Unit {
    val owner = androidx.activity.compose.LocalOnBackPressedDispatcherOwner.current
    return remember(owner) { { owner?.onBackPressedDispatcher?.onBackPressed() } }
}

/** A firmer buzz than the tick: the screen is closing. */
@Composable
fun rememberExitBuzz(): () -> Unit {
    val view = LocalView.current
    return remember(view) { { view.crownBuzz(HapticFeedbackConstants.LONG_PRESS) } }
}

/**
 * Crown scrolling for a scaling list: it follows the crown pixel for pixel, a tick an item.
 * Turning on up past the top closes the screen ([onExit], back by default).
 */
@Composable
fun CrownScroll(
    list: ScalingLazyListState,
    onExit: (() -> Unit)? = rememberBack(),
    onPinch: (PinchAction) -> Unit,
    onSelect: () -> Unit = {},
    /** 0 to 1 as a turn past the top goes toward leaving; back to 0 when it stops or reverses. */
    onEdge: (Float) -> Unit = {},
) {
    val scope = rememberCoroutineScope()
    val tick = rememberTick()
    val buzz = rememberExitBuzz()
    val steps = remember { CrownSteps(LIST_TICK_PX) }
    val exit = remember { EdgeExit() }
    val leaving = remember(list) { java.util.concurrent.atomic.AtomicBoolean() }
    val bump = rememberEndBump()
    val edge by rememberUpdatedState(onEdge)
    val rest = remember { arrayOfNulls<Job>(1) }
    fun settle() {
        rest[0]?.cancel()
        exit.reset()
        edge(0f)
    }
    CrownInput(onSelect, onPinch) { px ->
        if (steps.feed(px) != 0) tick()
        scope.launch {
            if (leaving.get()) return@launch
            val used = list.scrollBy(px)
            val stuck = kotlin.math.abs(used) < kotlin.math.abs(px) * 0.5f
            bump(stuck)
            // Up, and the list hardly moved: it is at the top.
            if (px < 0 && stuck) {
                val out = onExit != null && exit.push(px - used)
                if (onExit != null) edge(if (out) 1f else exit.progress)
                // A turn that stops short is a nudge, not half a goodbye: it does not add to the next.
                rest[0]?.cancel()
                rest[0] = scope.launch {
                    delay(EXIT_REST_MS)
                    settle()
                }
                if (out && onExit != null) {
                    leaving.set(true)
                    buzz()
                    CrownBus.quiet()
                    onExit()
                    // Still here after that (nothing took the back): the crown is not left dead.
                    delay(EXIT_QUIET_MS)
                    leaving.set(false)
                    settle()
                }
            } else {
                settle()
            }
        }
    }
}

/** One soft knock on reaching an end, and no more until the turn moves something again. */
@Composable
internal fun rememberEndBump(): (Boolean) -> Unit {
    val view = LocalView.current
    return remember(view) {
        var held = false
        { stuck: Boolean ->
            if (stuck && !held) view.crownBuzz(HapticFeedbackConstants.KEYBOARD_TAP)
            held = stuck
        }
    }
}

/** A pause this long forgets a turn past the end that did not go far enough to leave. */
const val EXIT_REST_MS = 700L

/** Crown travel past an end that closes a screen: a firm turn, more than a nudge. */
const val EXIT_PX = 150f

/** How long the crown is swallowed after a screen closed by it. */
const val EXIT_QUIET_MS = 450L

/** Crown travel for one list tick: about a chip's height. */
const val LIST_TICK_PX = 52f

/** Crown travel for one loop frame. */
const val FRAME_STEP_PX = 70f
