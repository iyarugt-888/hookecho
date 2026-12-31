package io.hookecho.HookEcho.auto

import android.graphics.Bitmap
import android.graphics.Rect
import androidx.car.app.SurfaceCallback
import androidx.car.app.SurfaceContainer
import io.hookecho.HookEcho.wear.Basemap
import io.hookecho.HookEcho.wear.BasemapTiles
import io.hookecho.HookEcho.wear.Radar
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The car's map surface. Gestures go to [onGesture] (the screen owns the model); drawing and
 * radar rendering run on one background thread, so the car's UI thread never waits on a decode.
 * The radar is rasterised at half the surface's resolution and drawn twice as large: a car
 * screen is viewed from a metre away and a full-resolution raster costs four times as much.
 */
class CarMapSurface(
    private val radar: Radar,
    private val model: () -> CarModel,
    private val onGesture: (CarModel.(Int, Int) -> CarModel) -> Unit,
) : SurfaceCallback {
    private val worker = Executors.newSingleThreadExecutor { Thread(it, "hookecho-car-map") }
    private val tiles = BasemapTiles { requestDraw(false) }
    private val queued = AtomicBoolean(false)
    @Volatile private var container: SurfaceContainer? = null
    @Volatile private var visible: Rect? = null
    @Volatile var radarDirty = true

    private var frame: Bitmap? = null
    private var frameView: io.hookecho.HookEcho.wear.View? = null

    override fun onSurfaceAvailable(surfaceContainer: SurfaceContainer) {
        container = surfaceContainer
        requestDraw(true)
    }

    override fun onSurfaceDestroyed(surfaceContainer: SurfaceContainer) {
        container = null
    }

    override fun onVisibleAreaChanged(visibleArea: Rect) {
        visible = Rect(visibleArea)
        requestDraw(true)
    }

    override fun onScroll(distanceX: Float, distanceY: Float) = onGesture { _, _ -> scroll(distanceX, distanceY) }

    override fun onScale(focusX: Float, focusY: Float, scaleFactor: Float) =
        onGesture { w, h -> scale(focusX, focusY, scaleFactor, w, h) }

    val width get() = container?.width ?: 0
    val height get() = container?.height ?: 0

    /** Redraw soon; [radarChanged] re-rasterises the radar too (new scan, product or view). */
    fun requestDraw(radarChanged: Boolean) {
        if (radarChanged) radarDirty = true
        if (!queued.compareAndSet(false, true)) return
        // A tile or a gesture can still arrive after the screen closed.
        runCatching {
            worker.execute {
                queued.set(false)
                runCatching { draw() }
            }
        }
    }

    private fun draw() {
        val c = container ?: return
        val surface = c.surface ?: return
        if (c.width <= 0 || c.height <= 0) return
        val m = model()
        val sv = CarMapPainter.surfaceView(m.view, c.width, c.height, visible)
        if (radarDirty || frameView != sv) {
            radarDirty = false
            frameView = sv
            frame = radar.render(sv, c.width, c.height, 2)?.frames?.lastOrNull()
        }
        val canvas = runCatching { surface.lockHardwareCanvas() }.getOrNull() ?: return
        try {
            CarMapPainter.paint(
                canvas, c.width, c.height, visible, m.view, frame, m.site, m.position, m.scan, m.product,
                { z, x, y -> tiles.get(Basemap.Topo, z, x, y) },
                density = c.dpi / 160f,
                storms = m.stormsNow(java.time.Instant.now()),
            )
        } finally {
            surface.unlockCanvasAndPost(canvas)
        }
    }

    fun close() {
        worker.shutdownNow()
        tiles.close()
    }

}
