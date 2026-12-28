package io.hookecho.HookEcho.wear

import android.content.ComponentName
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import androidx.concurrent.futures.CallbackToFutureAdapter
import androidx.wear.protolayout.DimensionBuilders.expand
import androidx.wear.protolayout.LayoutElementBuilders
import androidx.wear.protolayout.ResourceBuilders
import androidx.wear.protolayout.TimelineBuilders
import androidx.wear.tiles.RequestBuilders
import androidx.wear.tiles.TileBuilders
import androidx.wear.tiles.TileService
import androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
import com.google.common.util.concurrent.ListenableFuture
import java.io.File
import java.time.Instant
import java.time.ZoneId
import java.util.concurrent.Executors
import org.json.JSONArray
import org.json.JSONObject

/** One picture of the tile and when it holds. The last has no end. */
internal data class TileFrame(val file: String, val from: Long, val until: Long?, val warned: Boolean, val words: String)

/**
 * The model-change tile. It is drawn when a reading, a warning or a setting changes, once for each
 * state it will pass through by itself: with a warning, after it, and out of date. The host steps
 * through them on time without the watch asking for anything.
 */
internal object PinTile {
    const val SIZE = 384
    private const val STATE = "frames.json"
    private val pen = Executors.newSingleThreadExecutor()
    private fun dir(c: Context) = File(c.filesDir, "pin-tile").apply { mkdirs() }

    /** What the drawing depends on besides the reading: when any differs the frames are drawn anew. */
    private fun key(c: Context) = ZoneId.systemDefault().id + "/" + c.resources.configuration.fontScale

    /** Draw again and tell the host and the faces. Safe from any thread; draws on its own. */
    fun refresh(c: Context) {
        val app = c.applicationContext
        pen.execute {
            runCatching { write(app) }
            runCatching { TileService.getUpdater(app).requestUpdate(ModelTileService::class.java) }
            runCatching { ComplicationDataSourceUpdateRequester.create(app, ComponentName(app, ModelChangeComplication::class.java)).requestUpdateAll() }
        }
    }

    /** The moments the picture changes by itself, from [now] on: the reading's end and the warning's. */
    fun changes(glance: PinGlance?, warning: PointWarning?, now: Long): List<Long> =
        listOfNotNull(glance?.until, warning?.until?.epochSecond).filter { it > now }.distinct().sorted()

    @Synchronized
    fun write(c: Context, now: Long = System.currentTimeMillis() / 1000) {
        val s = WatchSettings.load(c)
        val pin = PinStore.face(c)
        val reading = pin?.let { PinStore.model(c, it) }
        val warning = WarningComplication.current(c)
        val scale = c.resources.configuration.fontScale
        val starts = listOf(now) + changes(pin?.glance(reading, s, now), warning, now)
        val before = dir(c).listFiles().orEmpty().filter { it.extension == "png" }
        val kept = runCatching { frames(c) }.getOrNull().orEmpty().map { it.file }
        val frames = starts.mapIndexed { i, at ->
            val glance = pin?.glance(reading, s, at)
            val event = warning?.takeIf { at < it.until.epochSecond }?.event
            val name = "$now-$i.png"
            File(dir(c), name).outputStream().use { check(render(glance, event, s, scale).compress(Bitmap.CompressFormat.PNG, 100, it)) }
            TileFrame(name, at, starts.getOrNull(i + 1), event != null, listOfNotNull(event, glance?.title, glance?.value, if (glance?.minor == true) "Under your ${pin.leastText(s)}" else null, glance?.hour, glance?.runs).joinToString(". "))
        }
        val o = JSONObject().put("key", key(c)).put("pin", pin?.id ?: 0).put("frames", JSONArray(frames.map {
            JSONObject().put("file", it.file).put("from", it.from).put("until", it.until ?: 0).put("warned", it.warned).put("words", it.words) }))
        val part = File(dir(c), "$STATE.part")
        part.writeText(o.toString())
        check(part.renameTo(File(dir(c), STATE)))
        // The pictures before these stay one more turn: the host asks for resources on its own time.
        before.filter { it.name !in kept && frames.none { f -> f.file == it.name } }.forEach { it.delete() }
    }

    private fun state(c: Context) = runCatching { JSONObject(File(dir(c), STATE).readText()) }.getOrNull()?.takeIf { it.optString("key") == key(c) }
    fun pin(c: Context) = state(c)?.optInt("pin") ?: 0
    /** Not while a write is replacing the pictures these name. */
    @Synchronized
    fun frames(c: Context): List<TileFrame>? = state(c)?.getJSONArray("frames")?.let { a ->
        (0 until a.length()).map { i -> a.getJSONObject(i).let { TileFrame(it.getString("file"), it.getLong("from"), it.getLong("until").takeIf { u -> u > 0 }, it.getBoolean("warned"), it.getString("words")) } }
            .takeIf { all -> all.isNotEmpty() && all.all { File(dir(c), it.file).isFile } }
    }
    fun png(c: Context, name: String) = File(dir(c), name).takeIf { name.matches(Regex("[0-9]+-[0-9]\\.png")) && it.isFile }

    fun render(g: PinGlance?, warning: String?, s: WatchSettings, fontScale: Float = 1f): Bitmap {
        val bitmap = Bitmap.createBitmap(SIZE, SIZE, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        canvas.drawColor(android.graphics.Color.BLACK)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
        // Text grows with the watch's setting as far as the rows allow; a line too long is drawn smaller, then cut.
        val grow = fontScale.coerceIn(1f, 1.18f)
        fun label(text: String, y: Float, size: Float, color: Long = Ink.TEXT, bold: Boolean = false, least: Float = .8f) {
            val half = SIZE / 2f - 8
            val dy = maxOf(kotlin.math.abs(y - SIZE / 2f), kotlin.math.abs(y - size - SIZE / 2f))
            val width = 2 * kotlin.math.sqrt(maxOf(0f, half * half - dy * dy)) - 10
            paint.isFakeBoldText = bold
            paint.color = color.toInt()
            paint.textSize = size * grow
            while (paint.measureText(text) > width && paint.textSize > size * least) paint.textSize -= 1f
            val shown = if (paint.measureText(text) <= width) text else text.take(paint.breakText(text, true, width - paint.measureText("…"), null)).trimEnd() + "…"
            canvas.drawText(shown, SIZE / 2f, y, paint)
        }
        // An official warning is named in full, on rows of its own.
        warning?.let {
            val tint = NwsAlerts.color(it).toLong() and 0xFFFFFFFF
            label("⚠ NWS", 44f, 21f, tint, true)
            label(it, 74f, 25f, tint, true, least = .6f)
        }
        if (g == null) {
            label("Model change", 172f, 32f, bold = true)
            label("Pin a model chart to", 212f, 22f, Ink.QUIET)
            label("the dashboard first", 242f, 22f, Ink.QUIET)
            return bitmap
        }
        val stale = g.state == ReadingState.Stale
        val low = if (warning == null) 0f else 22f
        label(g.title, 80f + low, 23f - low / 11, s.accent.argb)
        label(g.value, 126f + low * .8f, if (g.state == ReadingState.Reading) 44f - low / 4 else 30f,
            if (stale) Ink.CAUTION else if (g.minor) Ink.QUIET else Ink.TEXT, true)
        val tone = if (stale) Ink.CAUTION else Ink.QUIET
        val top = 157f + low * .7f
        if (g.dated) { label(g.hour, top, 22f, tone); label(g.runs, top + 27, 21f, tone) } else label("${g.hour} · ${g.runs}", top, 22f, tone)
        if (!stale) chart(canvas, g, top + if (g.dated) 45 else 20)
        label(g.next ?: "", 311f, 22f)
        label(g.source, 338f, 19f, Ink.QUIET)
        label("Refresh", 364f, 19f, s.accent.argb)
        return bitmap
    }

    /** Both runs over the hours read, the hour chosen marked. An hour a run lacks is a gap with a tick under it. */
    private fun chart(canvas: Canvas, g: PinGlance, top: Float) {
        val times = ChartMath.times(g.series)
        val (lo, hi) = ChartMath.range(g.series) ?: return
        if (times.size < 2) return
        val left = 46f
        val right = SIZE - 46f
        val bottom = 272f
        fun x(t: Long) = left + (right - left) * (t - times.first()) / (times.last() - times.first()).toFloat()
        fun y(v: Double) = (bottom - (bottom - top) * (v - lo) / (hi - lo)).toFloat()
        val p = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeWidth = 2f; color = Ink.LINE.toInt() }
        canvas.drawLine(left, bottom + 8, right, bottom + 8, p)
        g.validAt?.let {
            p.color = Ink.SELECT.toInt()
            canvas.drawLine(x(it), top - 4, x(it), bottom + 8, p)
        }
        for ((n, s) in g.series.withIndex().reversed()) {
            p.color = s.color.toInt()
            p.strokeWidth = if (n == 0) 5f else 3.5f
            for (run in ChartMath.runs(s)) {
                val path = Path()
                for (i in run) if (i == run.first) path.moveTo(x(s.times[i]), y(s.values[i]!!)) else path.lineTo(x(s.times[i]), y(s.values[i]!!))
                if (run.first == run.last) canvas.drawPoint(x(s.times[run.first]), y(s.values[run.first]!!), p) else canvas.drawPath(path, p)
            }
            p.color = Ink.CAUTION.toInt()
            p.strokeWidth = 4f
            s.times.indices.filter { s.values[it] == null }.forEach { canvas.drawLine(x(s.times[it]) - 5, bottom + 8, x(s.times[it]) + 5, bottom + 8, p) }
        }
    }
}

/** Hands the host what [PinTile] drew. It reads files, and asks for a reading only when told to. */
class ModelTileService : TileService() {
    override fun onTileRequest(request: RequestBuilders.TileRequest): ListenableFuture<TileBuilders.Tile> = answer("model-tile") {
        if (request.currentState.lastClickableId == REFRESH) PinWorker.now(this, PinTile.pin(this)) else PinWorker.stale(this, radar = false)
        tile(this, System.currentTimeMillis() / 1000)
    }

    override fun onTileResourcesRequest(request: RequestBuilders.ResourcesRequest): ListenableFuture<ResourceBuilders.Resources> = answer("model-resources") {
        pictures(this, request.version)
    }

    private fun <T> answer(name: String, make: () -> T): ListenableFuture<T> = CallbackToFutureAdapter.getFuture { done ->
        executor.execute { runCatching(make).onSuccess { done.set(it) }.onFailure { done.setException(it) } }
        name
    }

    companion object {
        const val REFRESH = "refresh"
        private val executor = Executors.newSingleThreadExecutor()

        internal fun tile(c: Context, now: Long): TileBuilders.Tile {
            val frames = PinTile.frames(c) ?: run { PinTile.write(c, now); PinTile.frames(c) }.orEmpty()
            val pin = PinTile.pin(c)
            val shown = frames.filter { it.until == null || it.until > now }
            val timeline = TimelineBuilders.Timeline.Builder()
            for ((i, f) in shown.withIndex()) {
                val entry = TimelineBuilders.TimelineEntry.Builder().setLayout(
                    LayoutElementBuilders.Layout.Builder().setRoot(layout(c, f, pin)).build())
                // The last one, without bounds, is also what shows whenever no other holds.
                if (f.until != null) entry.setValidity(TimelineBuilders.TimeInterval.Builder()
                    .setStartMillis((if (i == 0) minOf(f.from, now) else f.from) * 1000).setEndMillis(f.until * 1000).build())
                timeline.addTimelineEntry(entry.build())
            }
            return TileBuilders.Tile.Builder().setResourcesVersion(shown.joinToString(",") { it.file }.ifEmpty { "none" })
                .setFreshnessIntervalMillis(60 * 60_000L).setTileTimeline(timeline.build()).build()
        }

        private fun layout(c: Context, f: TileFrame, pin: Int): LayoutElementBuilders.Box {
            val zones = buildList {
                if (f.warned) add(TileZone(MapActivity.SCREEN_ALERTS, "Open the warning", 84f))
                add(TileZone(if (pin == 0) "dashboard" else "pin/$pin", f.words, if (f.warned) 260f else 344f))
                if (pin != 0) add(TileZone(REFRESH, "Refresh", 40f))
            }
            return LayoutElementBuilders.Box.Builder().setWidth(expand()).setHeight(expand())
                .addContent(LayoutElementBuilders.Image.Builder().setResourceId(f.file).setWidth(expand()).setHeight(expand())
                    .setContentScaleMode(LayoutElementBuilders.CONTENT_SCALE_MODE_FIT).build())
                .addContent(tileTargets(c.packageName, zones)).build()
        }

        internal fun pictures(c: Context, version: String): ResourceBuilders.Resources {
            val out = ResourceBuilders.Resources.Builder().setVersion(version)
            for (name in version.split(',')) {
                val png = PinTile.png(c, name) ?: continue
                out.addIdToImageMapping(name, ResourceBuilders.ImageResource.Builder().setInlineResource(
                    ResourceBuilders.InlineImageResource.Builder().setData(png.readBytes()).setWidthPx(PinTile.SIZE).setHeightPx(PinTile.SIZE)
                        .setFormat(ResourceBuilders.IMAGE_FORMAT_UNDEFINED).build()).build())
            }
            return out.build()
        }
    }
}

/** The signed change of the pinned model line at its hour. Out of date by the face's own clock. */
class ModelChangeComplication : StatefulComplication() {
    override val code = 107
    override val screen get() = PinStore.face(this)?.let { "pin/${it.id}" } ?: "dashboard"
    override val icon = R.drawable.ic_model_change
    override val example = FaceReading(ReadingState.Reading, "+3.2°F", "6 pm", "▲ +3.2°F at 6 pm",
        "HRRR 18Z vs 17Z", "Model change +3.2°F at 6 pm")

    override fun slots(now: Instant): List<FaceSlot> {
        val pin = PinStore.face(this) ?: return listOf(FaceSlot(FaceReading(ReadingState.Missing, "Pin", "Model",
            "Pin a model chart", "Model change", "Model change. Pin a model chart to the dashboard first."), null))
        return modelSlots(pin, PinStore.model(this, pin), WatchSettings.load(this), now.epochSecond)
    }
}

internal fun modelSlots(pin: ModelPin, r: ModelReading?, s: WatchSettings, now: Long, zone: ZoneId = ZoneId.systemDefault()): List<FaceSlot> {
    fun slot(at: Long): FaceSlot {
        val g = pin.glance(r, s, at, zone)
        val hour = g.validAt?.let { hourText(it, zone) }
        // A change from a past day must not read as today's.
        val old = g.validAt != null && at >= g.validAt + 1800 && g.state == ReadingState.Reading
        val title = when {
            old -> java.time.format.DateTimeFormatter.ofPattern("d MMM", java.util.Locale.US).format(Instant.ofEpochSecond(g.validAt!!).atZone(zone))
            hour != null -> hour
            else -> "Model"
        }
        val small = if (g.minor) ", under your ${pin.leastText(s)}" else ""
        val long = if (g.state == ReadingState.Reading) "${g.value} at ${g.hour}$small" else g.value
        return FaceSlot(FaceReading(g.state, g.short, title, long, "${pin.view.field.short} · ${g.runs}",
            "Model change. ${g.title}. ${g.value} at ${g.hour}$small. ${g.runs}. ${g.source}."), g.until?.let(Instant::ofEpochSecond))
    }
    val first = slot(now)
    return if (first.until == null) listOf(first) else listOf(first, slot(first.until.epochSecond))
}
