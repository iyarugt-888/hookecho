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

// Wrist acceleration is only a proxy for finger contact. Keep it out of the activation path.
internal class PinchDetector(sensitivity: Int = 1) {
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
            reset(t)
            return false
        }
        last = t
        if (t < ready) return false
        if (settle >= 0) {
            if (delta > .65f) {
                reset(t)
                return false
            }
            if (t >= settle) {
                reset(t)
                ready = t + 1400
                return true
            }
            return false
        }
        if (first >= 0 && t - first > 550) first = -1
        if (delta < threshold) return false
        if (first < 0) {
            first = t
            ready = t + 100
            return false
        }
        if (t - first < 160) {
            reset(t)
            return false
        }
        ready = t + 95
        settle = t + 185
        return false
    }
}

internal object PinchGuard {
    var until = 0L
        private set

    fun input() {
        until = SystemClock.elapsedRealtime() + 650
    }
}

@Composable
private fun MotionPair(
    route: String,
    sensitivity: Int,
    status: (String?) -> Unit,
    hit: () -> Unit,
) {
    val activity = LocalOnBackPressedDispatcherOwner.current as? ComponentActivity ?: return
    val view = LocalView.current
    val action by rememberUpdatedState(hit)
    DisposableEffect(activity, view, route, sensitivity) {
        val manager = activity.getSystemService(SensorManager::class.java)
        val accel = manager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)
        val gyro = manager.getDefaultSensor(Sensor.TYPE_GYROSCOPE)
        val detector = PinchDetector(sensitivity)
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
                    val t = event.timestamp / 1000000
                    val a = event.values
                    if (event.sensor.type == Sensor.TYPE_GYROSCOPE) {
                        rotation = sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2])
                        rotatedAt = t
                        if (rotation > .85f) detector.reset(t)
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
                        PinchGuard.input()
                        action()
                    }
                }
            }
        fun stop() {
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
internal fun PinchNavigation(route: String, sensitivity: Int) {
    val back = rememberBack()
    val buzz = rememberExitBuzz()
    MotionPair(route, sensitivity, {}) {
        CrownBus.quiet()
        buzz()
        back()
    }
}

internal fun pinchRows(
    count: Int,
    error: String?,
    enabled: Boolean,
    change: (Boolean) -> Unit,
    back: () -> Unit,
    sensitivity: Int,
    tune: () -> Unit,
) =
    buildList<Row> {
        add {
            androidx.wear.compose.material.ListHeader {
                androidx.wear.compose.material.Text("Pinch test")
            }
        }
        info(error ?: "Test pairs · $count")
        pick("Sensitivity", listOf("Low", "Normal", "High")[sensitivity], tune)
        info("Hold still. Tap thumb to index twice, about ¼ second apart.")
        info("Wait two seconds and repeat. Lower sensitivity for false triggers.")
        info("This detects wrist motion. Check for misses and false triggers before enabling Back.")
        if (enabled || error == null) add { Toggle("Pinch to go back", enabled, change) }
        info("Experimental · active in menus and tools only. No navigation on this test screen.")
        pick("Done", "Settings", back)
    }

@Composable
internal fun PinchLab(settings: WatchSettings, update: (WatchSettings) -> Unit, back: () -> Unit) {
    var count by remember(settings.pinchSensitivity) { mutableIntStateOf(0) }
    var error by remember { mutableStateOf<String?>("Checking sensors…") }
    val tick = rememberTick()
    MotionPair("test", settings.pinchSensitivity, { error = it }) {
        count++
        tick()
    }
    WeatherMenu(
        "pinch",
        pinchRows(
            count,
            error,
            settings.pinchBack,
            { update(settings.copy(pinchBack = it)) },
            back,
            settings.pinchSensitivity,
        ) {
            update(settings.copy(pinchSensitivity = (settings.pinchSensitivity + 1) % 3))
        },
        back,
    )
}
