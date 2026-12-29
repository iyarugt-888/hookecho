package io.hookecho.HookEcho.wear

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.DashPathEffect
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
import com.google.common.util.concurrent.ListenableFuture
import java.io.File
import java.time.Duration
import java.time.Instant
import java.time.ZoneId

/**
 * The forecast tile: the phone's background HRRR forecast at your location (`ForecastWorker.kt`
 * on the phone, every few hours), as compact graphs of the products picked in the watch's
 * settings — each with its value now, its range over the day, and a line from three hours back to
 * a day ahead with now marked. Drawn into one image when a forecast arrives or the choice
 * changes ([refresh]); a tap opens the forecast screen, where each graph is crown-read.
 */
object ForecastTile {
    /** Every product the phone can read for it, with the tile's short name. */
    val PRODUCTS: List<Pair<String, String>> = listOf(
        "t2m" to "Temp", "td2m" to "Dew pt", "rh2m" to "RH", "wind10m" to "Wind", "gust" to "Gust",
        "cape" to "CAPE", "refc" to "Refl", "precip" to "Precip", "mslp" to "Pressure", "tcdc" to "Cloud",
        "vis" to "Vis", "pwat" to "PWAT", "t850" to "T 850", "z500" to "Z 500", "snod" to "Snow",
    )
    val SLUGS: Set<String> = PRODUCTS.map { it.first }.toSet()
    val DEFAULT = listOf("t2m", "cape", "refc", "precip")
    /** The most graphs a tile holds and stays readable. */
    const val MAX = 4
    const val SIZE = 384
    private const val PNG = "forecast_tile.png"

    fun shortName(slug: String) = PRODUCTS.firstOrNull { it.first == slug }?.second ?: slug

    /** [current] with [slug] added (at the end) or removed; never more than [MAX], never empty. */
    fun toggle(current: List<String>, slug: String): List<String> = when {
        slug in current -> (current - slug).ifEmpty { current }
        current.size >= MAX -> current
        else -> current + slug
    }

    fun runLabel(run: Instant?): String = run?.let {
        WatchTime.date(it)
    } ?: "run unknown"

    // The background job runs every few hours. Track each run independently of receipt.
    internal fun currentRun(line: ForecastLine, now: Instant): Boolean =
        line.run?.let { it <= now && now < it.plusSeconds(6 * 3600L) } == true

    /** "HRRR 6:00 am · 2 h ago · every 4 h": the tile's header. */
    fun header(f: PhoneForecast, now: Instant, zone: ZoneId = ZoneId.systemDefault()): String {
        val run = f.run?.let { WatchTime.time(it, zone) }
        if (f.generated > now || f.lines.any { it.times.isNotEmpty() && !currentRun(it, now) })
            return "HRRR · stale or unknown run"
        if (!f.done) return "HRRR · partial forecast"
        val age = Duration.between(f.generated, now).toMinutes().coerceAtLeast(0)
        val ago = when {
            age < 2 -> "now"
            age < 90 -> "$age min ago"
            else -> "${Math.round(age / 60.0)} h ago"
        }
        return listOfNotNull("HRRR" + (run?.let { " $it" } ?: ""), ago, f.everyH.takeIf { it > 0 }?.let { "every $it h" }).joinToString(" · ")
    }

    /** The header of a picture that is looked at later: when its values are for, not how long ago that was. */
    internal fun drawnHeader(f: PhoneForecast, now: Instant, zone: ZoneId = ZoneId.systemDefault()): String =
        header(f, now, zone).takeIf { "stale" in it || "partial" in it }
            ?: ("HRRR " + f.run?.let { WatchTime.time(it, zone) }.orEmpty()).trim() + " · at " + WatchTime.time(now, zone)

    /** When the picture drawn at [now] stops being true: the first of its runs to go out of date. Null when it says so already. */
    internal fun holdsUntil(f: PhoneForecast?, now: Instant): Instant? =
        f?.lines.orEmpty().filter { it.times.isNotEmpty() }.mapNotNull { it.run?.plusSeconds(6 * 3600L) }
            .minOrNull()?.takeIf { it > now }

    /** The tile image: a graph a product, in [products]' order, from [f]. */
    fun render(f: PhoneForecast?, products: List<String>, now: Instant, zone: ZoneId = ZoneId.systemDefault(), size: Int = SIZE): Bitmap {
        val bmp = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val c = Canvas(bmp)
        c.drawColor(android.graphics.Color.BLACK)
        val text = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Ink.TEXT.toInt(); textAlign = Paint.Align.CENTER }
        val s = size / 384f
        if (f == null) {
            text.textSize = 28 * s
            c.drawText("HRRR forecast", size / 2f, size * 0.42f, text)
            text.textSize = 21 * s
            text.color = Ink.QUIET.toInt()
            c.drawText("Turn it on in Watch tiles", size / 2f, size * 0.53f, text)
            c.drawText("or HookEcho on your phone", size / 2f, size * 0.60f, text)
            return bmp
        }
        // Where, then the run and its age: the longer line goes where the round screen is wider.
        text.textSize = 18 * s
        text.color = Ink.QUIET.toInt()
        c.drawText(formatPoint(f.lat, f.lon), size / 2f, 43 * s, text)
        text.textSize = 20 * s
        text.color = Ink.TEXT.toInt()
        c.drawText(drawnHeader(f, now, zone), size / 2f, 69 * s, text)
        val rows = products.take(MAX).mapNotNull { p -> f.lines.firstOrNull { it.product == p } }
        if (rows.isEmpty()) {
            text.textSize = 24 * s
            c.drawText("No values yet", size / 2f, size / 2f, text)
            return bmp
        }
        val top = 84 * s
        val bottom = size - 58 * s
        val rowH = (bottom - top) / rows.size
        val left = 54 * s
        val right = size - 54 * s
        val label = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Ink.QUIET.toInt(); textSize = 20 * s }
        val value = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Ink.TEXT.toInt(); textSize = 26 * s; isFakeBoldText = true }
        val small = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Ink.QUIET.toInt(); textSize = 18 * s; textAlign = Paint.Align.RIGHT }
        val line = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeWidth = 3f * s; strokeJoin = Paint.Join.ROUND; strokeCap = Paint.Cap.ROUND }
        val dash = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = 0x99FFFFFF.toInt(); strokeWidth = 1.2f * s; pathEffect = DashPathEffect(floatArrayOf(4 * s, 4 * s), 0f)
        }
        val nowS = now.epochSecond
        rows.forEachIndexed { i, l ->
            val y0 = top + i * rowH
            val series = forecastSeries(l)
            val ts = ChartMath.times(listOf(series))
            val atNow = if (f.generated > now || !currentRun(l, now)) null
                else ts.getOrNull(ChartMath.nearest(ts, nowS))
                    ?.takeIf { kotlin.math.abs(it - nowS) <= 2700 }
                    ?.let { ChartMath.valueAt(series, it) }
            // Name and value now on the left; the line across the rest.
            c.drawText(shortName(l.product), left, y0 + 19 * s, label)
            c.drawText(atNow?.let { ChartMath.format(it, l.unit, l.decimals) } ?: "—", left, y0 + 45 * s, value)
            val gx0 = left + 112 * s
            val gy0 = y0 + 6 * s
            val gy1 = y0 + rowH - 25 * s
            val range = ChartMath.range(listOf(series))
            if (range != null && ts.size >= 2) {
                val (lo, hi) = range
                val t0 = ts.first()
                val span = maxOf(1L, ts.last() - t0)
                fun x(t: Long) = gx0 + (right - gx0) * ((t - t0).toFloat() / span)
                fun y(v: Double) = (gy1 - (gy1 - gy0) * ((v - lo) / (hi - lo))).toFloat()
                if (nowS in t0..ts.last()) c.drawLine(x(nowS), gy0, x(nowS), gy1, dash)
                val path = Path()
                var pen = false
                for (k in l.times.indices) {
                    val v = l.values.getOrNull(k)
                    if (v == null) {
                        pen = false
                        continue
                    }
                    val px = x(l.times[k])
                    val py = y(v)
                    if (pen) path.lineTo(px, py) else path.moveTo(px, py)
                    pen = true
                }
                line.color = l.color.toInt()
                c.drawPath(path, line)
                ChartMath.spread(series, l.unit, l.decimals)?.let { c.drawText(it, right, gy1 + 19 * s, small) }
            }
        }
        // The day's end in local time, so the axis is read as the watch's clock.
        text.textSize = 19 * s
        text.color = Ink.QUIET.toInt()
        val t1 = rows.flatMap { it.times.toList() }.maxOrNull()
        if (t1 != null) {
            c.drawText(
                "to " + WatchTime.day(Instant.ofEpochSecond(t1), zone),
                size / 2f, size - 29 * s, text,
            )
        }
        return bmp
    }

    private fun clockPrefs(context: Context) = context.getSharedPreferences("forecast_clock", Context.MODE_PRIVATE)

    fun rows(context: Context) = clockPrefs(context).getString("rows", "").orEmpty()
        .split(",").filter { it in SLUGS }.take(MAX)

    internal fun until(context: Context): Instant? =
        clockPrefs(context).getLong("until", 0).takeIf { it > 0 }?.let(Instant::ofEpochSecond)

    fun png(context: Context): File? = File(context.filesDir, PNG).takeIf {
        it.exists() && clockPrefs(context).getString("zone12", null) == ZoneId.systemDefault().id
    }

    /** Redraw the tile's image from the latest forecast and the chosen products, then the tile. */
    @Synchronized
    fun refresh(context: Context, notify: Boolean = true) {
        PhoneData.load(context)
        val settings = WatchSettings.load(context)
        val zone = ZoneId.systemDefault()
        val forecast = PhoneData.background.value
        val now = Instant.now()
        val bmp = render(forecast, settings.tileProducts, now, zone)
        val tmp = File(context.filesDir, "$PNG.tmp")
        tmp.outputStream().use { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }
        if (!tmp.renameTo(File(context.filesDir, PNG))) return
        val rows = settings.tileProducts.filter { id -> forecast?.lines?.any { it.product == id } == true }
        clockPrefs(context).edit().putString("zone12", zone.id).putString("rows", rows.joinToString(","))
            .putLong("until", holdsUntil(forecast, now)?.epochSecond ?: 0).apply()
        if (notify) {
            RuleStore.refresh(context, RuleSource.Model)
            TileService.getUpdater(context).requestUpdate(ForecastTileService::class.java)
            androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
                .create(context, android.content.ComponentName(context, TemperatureComplication::class.java))
                .requestUpdateAll()
        }
    }
}

open class ForecastTileService : TileService() {
    protected open val today = false
    private fun image() = if (today) File(filesDir, "today.png").takeIf { it.exists() } else ForecastTile.png(this)

    override fun onTileRequest(requestParams: RequestBuilders.TileRequest): ListenableFuture<TileBuilders.Tile> {
        // Both tile types read local storage and may rasterize charts. Keep this off the main thread.
        return CallbackToFutureAdapter.getFuture { completion ->
            executor.execute {
                runCatching {
                    val until = if (today) TodayTile.write(this)
                    else {
                        val age = System.currentTimeMillis() - (ForecastTile.png(this)?.lastModified() ?: 0L)
                        if (age !in 0L until 15 * 60_000L || ForecastTile.rows(this).isEmpty()) ForecastTile.refresh(this, notify = false)
                        ForecastTile.until(this)
                    }
                    buildTile(Instant.now(), until)
                }.onSuccess { completion.set(it) }.onFailure { completion.setException(it) }
            }
            if (today) "today-tile" else "forecast-tile"
        }
    }

    /** The picture until [until], when what it shows runs out, and then words saying so: the host may not ask again by then. */
    internal fun buildTile(now: Instant, until: Instant?): TileBuilders.Tile {
        val timeline = TimelineBuilders.Timeline.Builder()
        val end = until?.takeIf { image() != null }
        if (end == null || end > now) timeline.addTimelineEntry(TimelineBuilders.TimelineEntry.Builder().setLayout(layout(true)).apply {
            if (end != null) setValidity(TimelineBuilders.TimeInterval.Builder().setStartMillis(now.toEpochMilli()).setEndMillis(end.toEpochMilli()).build())
        }.build())
        if (end != null) timeline.addTimelineEntry(TimelineBuilders.TimelineEntry.Builder().setLayout(layout(false)).build())
        return TileBuilders.Tile.Builder()
            .setResourcesVersion(image()?.lastModified()?.toString() ?: "none")
            // The hour in the picture moves on: redrawn every half hour regardless.
            .setFreshnessIntervalMillis(30 * 60_000L)
            .setTileTimeline(timeline.build())
            .build()
    }

    private fun layout(current: Boolean): LayoutElementBuilders.Layout {
        val png = image()
        val root = LayoutElementBuilders.Box.Builder()
            .setWidth(expand())
            .setHeight(expand())

        if (!current) {
            root.addContent(LayoutElementBuilders.Text.Builder()
                .setText((if (today) "Today" else "HRRR forecast") + " is out of date\nTap to open").setMaxLines(3)
                .setFontStyle(LayoutElementBuilders.FontStyle.Builder().setSize(androidx.wear.protolayout.DimensionBuilders.sp(14f))
                    .setColor(androidx.wear.protolayout.ColorBuilders.argb(Ink.CAUTION.toInt())).build()).build())
        } else if (png != null) {
            root.addContent(
                LayoutElementBuilders.Image.Builder()
                    .setResourceId(IMAGE)
                    .setWidth(expand())
                    .setHeight(expand())
                    .setContentScaleMode(LayoutElementBuilders.CONTENT_SCALE_MODE_FIT)
                    .build(),
            )
        }
        val settings = WatchSettings.load(this)
        val zones = when {
            !settings.tilePlots -> listOf(if (today) TileZone("today", "Today", 1f) else TileZone("forecast", "Forecast", 1f))
            today -> listOf(TileZone("today", "Open Today", 218f),
                TileZone("plot/${settings.tileMetric.name}", settings.tileMetric.label, 166f))
            else -> forecastZones(ForecastTile.rows(this))
        }
        root.addContent(tileTargets(packageName, zones))
        return LayoutElementBuilders.Layout.Builder().setRoot(root.build()).build()
    }

    override fun onTileResourcesRequest(requestParams: RequestBuilders.ResourcesRequest): ListenableFuture<ResourceBuilders.Resources> {
        return CallbackToFutureAdapter.getFuture { completion ->
            executor.execute {
                runCatching { resourcesForTile() }
                    .onSuccess { completion.set(it) }.onFailure { completion.setException(it) }
            }
            "forecast-resources"
        }
    }

    private fun resourcesForTile(): ResourceBuilders.Resources {
        val png = image()
        val res = ResourceBuilders.Resources.Builder().setVersion(png?.lastModified()?.toString() ?: "none")
        if (png != null) {
            res.addIdToImageMapping(
                IMAGE,
                ResourceBuilders.ImageResource.Builder()
                    .setInlineResource(
                        ResourceBuilders.InlineImageResource.Builder()
                            .setData(png.readBytes())
                            .setWidthPx(ForecastTile.SIZE)
                            .setHeightPx(ForecastTile.SIZE)
                            .setFormat(ResourceBuilders.IMAGE_FORMAT_UNDEFINED)
                            .build(),
                    )
                    .build(),
            )
        }
        return res.build()
    }

    private companion object {
        val executor = java.util.concurrent.Executors.newSingleThreadExecutor()
        const val IMAGE = "forecast"
    }
}
