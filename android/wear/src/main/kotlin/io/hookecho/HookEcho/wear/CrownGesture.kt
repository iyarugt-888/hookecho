package io.hookecho.HookEcho.wear

/** After a pause, rock clockwise, back, clockwise. Never dispatch a click on a timer.
 * Buffer the short prefix so opening the wheel doesn't zoom or change the selection.
 */
internal class CrownGesture {
    data class Result(val move: Float = 0f, val select: Boolean = false)
    private var last = -1000L
    private var stroke = 0f
    private var first = 0f
    var phase = 0
        private set

    fun expire(): Result {
        val move = first + stroke
        phase = 0
        first = 0f
        stroke = 0f
        return Result(move)
    }

    fun feed(px: Float, now: Long): Result {
        val gap = now - last
        last = now
        if (phase != 0 && gap >= WINDOW) return Result(expire().move + px)
        if (phase == 0) {
            if (gap < 550 || px <= 0) return Result(px)
            phase = 1
        }
        if (phase == 1 && px < 0) {
            if (stroke < MIN) return Result(expire().move + px)
            first = stroke
            stroke = 0f
            phase = 2
        } else if (phase == 2 && px > 0) {
            val select = stroke <= -MIN && px <= MAX
            val pending = expire()
            return if (select) Result(select = true) else Result(pending.move + px)
        }
        stroke += px
        return if (kotlin.math.abs(stroke) > MAX) expire() else Result()
    }

    companion object {
        const val WINDOW = 360L
        private const val MIN = 12f
        private const val MAX = 112f
    }
}
