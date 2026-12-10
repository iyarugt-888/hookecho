package io.hookecho.HookEcho.auto

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorMatrix
import android.graphics.ColorMatrixColorFilter
import android.graphics.DashPathEffect
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import io.hookecho.HookEcho.wear.MapMath
import io.hookecho.HookEcho.wear.Product
import io.hookecho.HookEcho.wear.Site
import io.hookecho.HookEcho.wear.StormCells
import io.hookecho.HookEcho.wear.View
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter

/**
 * Paints the car's map surface: the dimmed USGS basemap, the radar frame, the 15 km circle around
 * the car, the radar site and the car, a scale bar and the scan time. Pure drawing on a [Canvas],
 * so the same code runs on the car's surface and in the off-device render test.
 *
 * The map is centred in the [visible] part of the surface (the host covers the rest with its
 * content pane and buttons), so [surfaceView] is where the whole surface's centre falls.
 */
object CarMapPainter {
    /** The view of the whole [width] × [height] surface that puts [view]'s centre mid-[visible]. */
    fun surfaceView(view: View, width: Int, height: Int, visible: Rect?): View =
        if (visible == null || visible.isEmpty) view
        else surfaceView(view, width, height, visible.exactCenterX().toDouble(), visible.exactCenterY().toDouble())

    /** The same, for a visible-area centre at [cx], [cy]. */
    fun surfaceView(view: View, width: Int, height: Int, cx: Double, cy: Double): View {
        val ll = MapMath.fromScreen(view, width - cx, height - cy, width, height)
        return view.copy(lat = ll[0], lon = ll[1])
    }

    private val time = DateTimeFormatter.ofPattern("HH:mm'Z'").withZone(ZoneOffset.UTC)
    private val dim = ColorMatrixColorFilter(ColorMatrix().apply { setScale(0.42f, 0.45f, 0.5f, 1f) })

    fun paint(
        canvas: Canvas,
        width: Int,
        height: Int,
        visible: Rect?,
        view: View,
        radar: Bitmap?,
        site: Site?,
        position: DoubleArray?,
        scan: Instant?,
        product: Product,
        tile: (Int, Int, Int) -> Bitmap?,
        density: Float = 1f,
        storms: StormCells? = null,
    ) {
        val area = visible?.takeUnless { it.isEmpty } ?: Rect(0, 0, width, height)
        val sv = surfaceView(view, width, height, visible)
        canvas.drawColor(Color.BLACK)
        val tilePaint = Paint(Paint.FILTER_BITMAP_FLAG).apply { colorFilter = dim }
        for (t in MapMath.tiles(sv, width, height)) {
            val bmp = tile(t.z, t.x, t.y) ?: continue
            val dst = RectF(t.left.toFloat(), t.top.toFloat(), (t.left + t.size).toFloat(), (t.top + t.size).toFloat())
            canvas.drawBitmap(bmp, Rect(0, 0, bmp.width, bmp.height), dst, tilePaint)
        }
        if (radar != null) {
            val p = Paint(Paint.FILTER_BITMAP_FLAG).apply { alpha = 220 }
            canvas.drawBitmap(radar, Rect(0, 0, radar.width, radar.height), Rect(0, 0, width, height), p)
        }
        val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 2f * density
            color = Color.WHITE
        }
        val fill = Paint(Paint.ANTI_ALIAS_FLAG)
        storms?.let { drawStorms(canvas, it, sv, width, height, density) }
        if (site != null) {
            val s = MapMath.toScreen(sv, site.lat, site.lon, width, height)
            fill.color = Color.WHITE
            canvas.drawCircle(s[0].toFloat(), s[1].toFloat(), 4f * density, fill)
            label(canvas, site.id, s[0].toFloat() + 7 * density, s[1].toFloat() - 6 * density, density)
        }
        if (position != null) {
            val c = MapMath.toScreen(sv, position[0], position[1], width, height)
            val r = (CarModel.NEAR_KM * 1000 / MapMath.metresPerPixel(position[0], sv.zoom)).toFloat()
            stroke.color = 0x99FFFFFF.toInt()
            stroke.strokeWidth = 1.5f * density
            canvas.drawCircle(c[0].toFloat(), c[1].toFloat(), r, stroke)
            fill.color = 0xFF4FC3F7.toInt()
            canvas.drawCircle(c[0].toFloat(), c[1].toFloat(), 7f * density, fill)
            stroke.color = Color.WHITE
            stroke.strokeWidth = 2f * density
            canvas.drawCircle(c[0].toFloat(), c[1].toFloat(), 7f * density, stroke)
        }
        scaleBar(canvas, area, sv, density)
        val caption = buildString {
            append(site?.id ?: "—")
            append(" ").append(product.label.lowercase())
            append(" · ")
            append(scan?.let(time::format) ?: "no scan")
        }
        val tp = text(density)
        val w = tp.measureText(caption)
        label(canvas, caption, area.right - w - 12 * density, area.bottom - 12 * density, density)
    }

    /**
     * Each storm cell as a magenta dot, with its forecast track dashed and a dot every 15 min,
     * then the rotation detections.
     */
    private fun drawStorms(canvas: Canvas, sc: StormCells, sv: View, width: Int, height: Int, density: Float) {
        val line = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 2f * density
            pathEffect = DashPathEffect(floatArrayOf(6 * density, 4 * density), 0f)
        }
        val dot = Paint(Paint.ANTI_ALIAS_FLAG)
        for (c in sc.cells) {
            val at = MapMath.toScreen(sv, c.lat, c.lon, width, height)
            if (c.track.isNotEmpty()) {
                val path = Path().apply { moveTo(at[0].toFloat(), at[1].toFloat()) }
                for (t in c.track) {
                    val q = MapMath.toScreen(sv, t.lat, t.lon, width, height)
                    path.lineTo(q[0].toFloat(), q[1].toFloat())
                }
                line.color = Color.BLACK
                line.strokeWidth = 4f * density
                canvas.drawPath(path, line)
                line.color = STORM
                line.strokeWidth = 2f * density
                canvas.drawPath(path, line)
                dot.color = STORM
                for (t in c.track) {
                    val q = MapMath.toScreen(sv, t.lat, t.lon, width, height)
                    canvas.drawCircle(q[0].toFloat(), q[1].toFloat(), 2.5f * density, dot)
                }
            }
            dot.color = Color.BLACK
            canvas.drawCircle(at[0].toFloat(), at[1].toFloat(), 6f * density, dot)
            dot.color = STORM
            canvas.drawCircle(at[0].toFloat(), at[1].toFloat(), 4.5f * density, dot)
        }
        // Rotation: a red triangle for a TVS, a yellow ring for a mesocyclone.
        val ring = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
        for (r in sc.rotations) {
            val at = MapMath.toScreen(sv, r.lat, r.lon, width, height)
            val x = at[0].toFloat()
            val y = at[1].toFloat()
            if (r.tornadic) {
                val k = 10f * density
                val tri = Path().apply {
                    moveTo(x - k, y - k * 0.6f)
                    lineTo(x + k, y - k * 0.6f)
                    lineTo(x, y + k)
                    close()
                }
                dot.color = 0xFFFF1744.toInt()
                canvas.drawPath(tri, dot)
                ring.color = Color.WHITE
                ring.strokeWidth = 2f * density
                canvas.drawPath(tri, ring)
            } else {
                ring.color = Color.BLACK
                ring.strokeWidth = 5f * density
                canvas.drawCircle(x, y, 9f * density, ring)
                ring.color = 0xFFFFEA00.toInt()
                ring.strokeWidth = 2.5f * density
                canvas.drawCircle(x, y, 9f * density, ring)
            }
        }
    }

    /** Storm cells: the watch's magenta, apart from radar and warning colours. */
    private const val STORM = 0xFFFF4FD8.toInt()

    /** The longest round distance (1, 2, 5 × 10ⁿ km) under a quarter of the visible width. */
    fun scaleKm(metresPerPixel: Double, maxPx: Double): Double {
        val maxKm = metresPerPixel * maxPx / 1000.0
        var best = 1.0
        var mag = 1.0
        while (mag <= 10_000) {
            for (m in doubleArrayOf(1.0, 2.0, 5.0)) if (m * mag <= maxKm) best = m * mag
            mag *= 10
        }
        return best
    }

    private fun scaleBar(canvas: Canvas, area: Rect, view: View, density: Float) {
        val mpp = MapMath.metresPerPixel(view.lat, view.zoom)
        val km = scaleKm(mpp, area.width() / 4.0)
        val px = (km * 1000 / mpp).toFloat()
        val x = area.left + 12 * density
        val y = area.bottom - 14 * density
        val p = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.WHITE
            strokeWidth = 2f * density
        }
        canvas.drawLine(x, y, x + px, y, p)
        canvas.drawLine(x, y - 5 * density, x, y, p)
        canvas.drawLine(x + px, y - 5 * density, x + px, y, p)
        label(canvas, "${km.toInt()} km", x, y - 8 * density, density)
    }

    private fun text(density: Float) = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        textSize = 14f * density
        setShadowLayer(3f * density, 0f, 0f, Color.BLACK)
    }

    private fun label(canvas: Canvas, s: String, x: Float, y: Float, density: Float) =
        canvas.drawText(s, x, y, text(density))
}
