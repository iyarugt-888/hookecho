package io.hookecho.HookEcho.wear

import android.hardware.*
import android.os.SystemClock
import android.view.ViewTreeObserver
import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import kotlin.math.sqrt

enum class PinchAction(val label: String) {
    Back("Back"),
    Next("Next"),
    Previous("Previous"),
    Select("Select"),
    Off("Off"), Today("Today"), Radar("Radar"), Layers("Radar ↔ layer"),
    Favorites("Quick menu"), PreviousProduct("Previous product"), Playback("Play / pause"),
    Timeline("Scrub scans"), SendView("Review phone view");

    fun next() = values()[(ordinal + 1) % values().size]

    companion object {
        fun saved(name: String?, fallback: PinchAction) =
            values().firstOrNull { it.name == name } ?: fallback
    }
}

// The wrist measures motion, not contact. Only wait for a third impulse when enabled.
internal class PinchDetector(sensitivity: Int = 1, private val triples: Boolean = false) {
    var detected = 0
        private set

    var rejected = 0
        private set
    var reason = ""
        private set

    fun reject(t: Long, why: String) {
        if (first >= 0) {
            rejected++
            reason = why
        }
        reset(t)
    }

    private var second = -1L
    private val threshold =
        when (sensitivity) {
            0 -> 1.45f
            2 -> .45f
            else -> .85f
        }
    private var first = -1L
    private var last = -1L
    private var ready = 0L
    private var settle = -1L

    fun reset(t: Long) {
        first = -1
        second = -1
        settle = -1
        ready = t + 400
        last = t
    }

    fun sample(t: Long, delta: Float, rotation: Float): Boolean {
        if (
            last < 0 ||
                t < last ||
                t - last > 85 ||
                !delta.isFinite() ||
                !rotation.isFinite() ||
                rotation > .85f ||
                delta > 6f
        ) {
            reject(t, "Motion or sensor gap")
            return false
        }
        last = t
        if (t < ready) return false
        if (settle >= 0) {
            if (triples && second >= 0 && t - second in 160..550 && delta >= threshold) {
                second = -1
                ready = t + 95
                settle = t + 185
                return false
            }
            if (delta > .65f || triples && delta >= threshold) {
                reject(t, "Extra motion")
                return false
            }
            if (t >= settle) {
                detected = if (second >= 0) 2 else 3
                reset(t)
                ready = t + 850
                return true
            }
            return false
        }
        if (first >= 0 && t - first > 550) {
            first = -1
            rejected++
            reason = "Too far apart"
        }
        if (delta < threshold) return false
        if (first < 0) {
            first = t
            ready = t + 100
            return false
        }
        if (t - first < 160) {
            reject(t, "Too close")
            return false
        }
        ready = t + 95
        second = t
        settle = t + if (triples) 560 else 185
        return false
    }
}

internal object PinchGuard {
    var serial = 0L
        private set

    var until = 0L
        private set

    fun input() {
        serial++
        suppress()
    }

    fun suppress() {
        until = SystemClock.elapsedRealtime() + 650
    }
}

@Composable
private fun MotionGesture(
    route: String,
    sensitivity: Int,
    triples: Boolean,
    status: (String?) -> Unit,
    diagnostic: ((Int, String) -> Unit)? = null,
    hit: (Int) -> Unit,
) {
    val activity = LocalOnBackPressedDispatcherOwner.current as? ComponentActivity ?: return
    val view = LocalView.current
    val action by rememberUpdatedState(hit)
    DisposableEffect(activity, view, route, sensitivity, triples) {
        val manager = activity.getSystemService(SensorManager::class.java)
        val accel = manager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)
        val gyro = manager.getDefaultSensor(Sensor.TYPE_GYROSCOPE)
        val detector = PinchDetector(sensitivity, triples)
        var reported = 0
        var active = false
        var rotation = 0f
        var rotatedAt = -1L
        var x = 0f
        var y = 0f
        var z = 0f
        val listener =
            object : SensorEventListener {
                override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) {}

                override fun onSensorChanged(event: SensorEvent) {
                    if (!active) return
                    if (diagnostic != null && reported != detector.rejected) {
                        reported = detector.rejected
                        diagnostic(reported, detector.reason)
                    }
                    val t = event.timestamp / 1000000
                    val a = event.values
                    if (event.sensor.type == Sensor.TYPE_GYROSCOPE) {
                        rotation = sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2])
                        rotatedAt = t
                        if (rotation > .85f) detector.reject(t, "Wrist rotation")
                        return
                    }
                    val dx = a[0] - x
                    val dy = a[1] - y
                    val dz = a[2] - z
                    x = a[0]
                    y = a[1]
                    z = a[2]
                    if (
                        t < PinchGuard.until ||
                            t - rotatedAt !in -50L..100L ||
                            SystemClock.elapsedRealtime() - t > 180
                    ) {
                        detector.reset(t)
                        return
                    }
                    if (
                        detector.sample(t, sqrt(dx * dx + dy * dy + dz * dz), rotation) &&
                            view.hasWindowFocus()
                    ) {
                        PinchGuard.suppress()
                        action(detector.detected)
                    }
                }
            }
        fun stop() {
            if (active) PinchGuard.input()
            active = false
            manager.unregisterListener(listener)
        }
        fun sync() {
            if (
                !activity.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) ||
                    !view.hasWindowFocus()
            ) {
                stop()
                return
            }
            if (active) return
            rotatedAt = -1
            detector.reset(SystemClock.elapsedRealtime())
            active =
                accel != null &&
                    gyro != null &&
                    manager.registerListener(listener, gyro, 20000) &&
                    manager.registerListener(listener, accel, 10000)
            if (!active) stop()
            status(if (active) null else "Motion sensors unavailable")
        }
        val observer = LifecycleEventObserver { _, _ -> sync() }
        val focus = ViewTreeObserver.OnWindowFocusChangeListener { sync() }
        activity.lifecycle.addObserver(observer)
        view.viewTreeObserver.addOnWindowFocusChangeListener(focus)
        sync()
        onDispose {
            activity.lifecycle.removeObserver(observer)
            if (view.viewTreeObserver.isAlive)
                view.viewTreeObserver.removeOnWindowFocusChangeListener(focus)
            stop()
        }
    }
}

@Composable
internal fun PinchNavigation(route: String, settings: WatchSettings, root: Boolean, navigate:(PinchAction)->Unit) {
    val back = rememberBack()
    val buzz = rememberExitBuzz()
    val tick = rememberTick()
    MotionGesture(route, settings.pinchSensitivity, settings.pinchTriple != PinchAction.Off, {}) {
        count ->
        val action = if (count == 3) settings.pinchTriple else settings.pinchDouble
        if(action in listOf(PinchAction.Today, PinchAction.Radar, PinchAction.Layers)){
            CrownBus.quiet()
            tick()
            navigate(action)
        } else if (action == PinchAction.Back && !root) {
            CrownBus.quiet()
            buzz()
            back()
        } else if (action != PinchAction.Off && CrownBus.pinch(action)) {
            CrownBus.quiet()
            tick()
        }
    }
}

internal fun pinchRows(
    pairs: Int,
    triples: Int,
    error: String?,
    s: WatchSettings,
    update: (WatchSettings) -> Unit,
    back: () -> Unit,
    diagnostic: String? = null,
) =
    buildList<Row> {
        add {
            androidx.wear.compose.material.ListHeader {
                androidx.wear.compose.material.Text("Pinch test")
            }
        }
        info(error ?: "2× $pairs   ·   3× $triples")
        pick("Double pinch", s.pinchDouble.label) {
            update(s.copy(pinchDouble = s.pinchDouble.next()))
        }
        pick("Triple pinch", s.pinchTriple.label) {
            update(s.copy(pinchTriple = s.pinchTriple.next()))
        }
        diagnostic?.let { info(it) }
        pick("Sensitivity", listOf("Low", "Normal", "High")[s.pinchSensitivity]) {
            update(s.copy(pinchSensitivity = (s.pinchSensitivity + 1) % 3))
        }
        info(
            "Tap thumb to index twice or three times, about ¼ second apart. Test here without navigating."
        )
        info(
            "Select opens controls. Repeat to confirm a highlighted list item. Next and Previous step through maps, charts and lists."
        )
        info(
            "On radar, Select opens the wheel. Back closes it. Motion can misfire. Set both actions to Off to disable."
        )
        pick("Done", "Settings", back)
    }

@Composable
internal fun PinchLab(settings: WatchSettings, update: (WatchSettings) -> Unit, back: () -> Unit) {
    var pairs by remember(settings.pinchSensitivity) { mutableIntStateOf(0) }
    var triples by remember(settings.pinchSensitivity) { mutableIntStateOf(0) }
    var error by remember { mutableStateOf<String?>("Checking sensors…") }
    val tick = rememberTick()
    var diagnostic by remember(settings.pinchSensitivity) { mutableStateOf("0 rejected") }
    MotionGesture("test", settings.pinchSensitivity, true, { error = it }, { count, reason ->
        diagnostic = "$count rejected · $reason"
    }) {
        if (it == 3) triples++ else pairs++
        tick()
    }
    WeatherMenu("pinch", pinchRows(pairs, triples, error, settings, update, back, diagnostic), back)
}

// Confirmation expires when focus changes or any physical touch/crown input intervenes.
internal class PinchConfirmation {
    private var target: Any? = null
    private var serial = -1L
    private var at = 0L

    fun clear() {
        target = null
    }

    fun confirm(item: Any, input: Long, now: Long): Boolean {
        if (item === target && serial == input && now - at in 850..5000) {
            clear()
            return true
        }
        target = item
        serial = input
        at = now
        return false
    }
}
