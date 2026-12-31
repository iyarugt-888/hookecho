package io.hookecho.HookEcho.wear

import androidx.concurrent.futures.CallbackToFutureAdapter
import androidx.compose.ui.graphics.toArgb
import androidx.wear.protolayout.ColorBuilders.argb
import androidx.wear.protolayout.DimensionBuilders.dp
import androidx.wear.protolayout.DimensionBuilders.expand
import androidx.wear.protolayout.DimensionBuilders.sp
import androidx.wear.protolayout.LayoutElementBuilders
import androidx.wear.protolayout.ModifiersBuilders
import androidx.wear.protolayout.ResourceBuilders
import androidx.wear.protolayout.TimelineBuilders
import androidx.wear.tiles.RequestBuilders
import androidx.wear.tiles.TileBuilders
import androidx.wear.tiles.TileService
import com.google.common.util.concurrent.ListenableFuture
import java.time.Duration
import java.time.Instant

/**
 * The radar tile: the newest scan around you over the map, with the site, product, age and the
 * strongest echo nearby, from the [Snapshot] the background refresh wrote. A tap opens the map.
 * No snapshot yet (first install, or never online) says so and asks for one.
 */
class RadarTileService : TileService() {
    override fun onTileRequest(requestParams: RequestBuilders.TileRequest): ListenableFuture<TileBuilders.Tile> = done(tile(Instant.now()))

    /** The tile and every change it makes by itself after [now]. */
    internal fun tile(now: Instant): TileBuilders.Tile {
        val settings = WatchSettings.load(this)
        val meta = Snapshot.meta(this)?.takeIf {
            radarAge(it.scan, now) != RadarAge.Expired && Snapshot.png(this, it.generation) != null
        }
        val warnings = WarningComplication.view(this)
        if (meta == null || radarAge(meta.scan, now) == RadarAge.Stale || warnings.at(now).needsCheck) RefreshWorker.requestStale(this)
        val version = meta?.generation ?: "none"
        // Off is a choice: the tile does not remark on it each time.
        val watched = settings.locationMode != LocationMode.Off
        val fix = if (meta?.origin == "Auto") currentFix(this) else null
        val zones = if (settings.radarPanel) listOf(
            TileZone("radar", "Open radar", 62f), TileZone("plot/radar", "Scan details", 38f)
        ) else listOf(TileZone("radar", "Open radar", 100f))

        // Host-rendered boundaries still expire data if WorkManager is deferred or offline.
        val timeline = TimelineBuilders.Timeline.Builder()
        val turns = warnings.from(now).mapNotNull { it.until }
        val end = maxOf(meta?.scan?.plusSeconds(1800) ?: now, turns.lastOrNull() ?: now)
        val changes = sortedSetOf(now, end)
        changes.addAll(turns)
        fix?.let {
            changes.add(Instant.ofEpochMilli(it.measured + 300_000))
            changes.add(Instant.ofEpochMilli(it.measured + 900_000))
        }
        meta?.let {
            for (minute in 1L..30L) changes.add(it.scan.plusSeconds(minute * 60))
            changes.add(Instant.ofEpochSecond(it.stormUntil))
            changes.add(Instant.ofEpochSecond(it.arrival))
        }
        fun entry(at: Instant, until: Instant?) {
            val frame = meta?.takeIf {
                validRadarScan(it.scan, at) && (it.origin != "Auto" || fix?.valid(at.toEpochMilli()) == true)
            }
            val alert = warnings.at(at).takeIf { watched }
            val layout = LayoutElementBuilders.Layout.Builder()
                .setRoot(content(frame, at, settings, alert, fix,
                    settings.locationMode == LocationMode.Auto && warnings.at(at).state == WarningState.NoPlace, zones)).build()
            val item = TimelineBuilders.TimelineEntry.Builder().setLayout(layout)
            if (until != null) item.setValidity(TimelineBuilders.TimeInterval.Builder()
                .setStartMillis(at.toEpochMilli()).setEndMillis(until.toEpochMilli()).build())
            timeline.addTimelineEntry(item.build())
        }
        changes.filter { it >= now && it <= end }.distinctBy { it.toEpochMilli() }
            .zipWithNext { a, b -> entry(a, b) }
        entry(end, null)
        return TileBuilders.Tile.Builder()
            .setResourcesVersion(version)
            .setFreshnessIntervalMillis(settings.refreshMin * 60_000L)
            .setTileTimeline(timeline.build()).build()
    }

    private fun content(meta: Snapshot.Meta?, now: Instant, settings: WatchSettings,
                        alert: WarningCoverage?, fix: WatchFix?, lost: Boolean, zones: List<TileZone>): LayoutElementBuilders.Box {
        val root = LayoutElementBuilders.Box.Builder()
            .setWidth(expand())
            .setHeight(expand())

        if (meta != null) {
            val location = when (meta.origin) {
                "Site" -> "at radar"
                "Manual" -> "at pin"
                else -> if (fix?.uncertain(now.toEpochMilli()) == false) "near you" else "last fix"
            }
            root.addContent(
                LayoutElementBuilders.Image.Builder()
                    .setResourceId(IMAGE)
                    .setWidth(expand())
                    .setHeight(expand())
                    .setContentScaleMode(LayoutElementBuilders.CONTENT_SCALE_MODE_CROP)
                    .build(),
            )
            root.addContent(
                LayoutElementBuilders.Box.Builder()
                    .setWidth(expand())
                    .setHeight(expand())
                    .setVerticalAlignment(LayoutElementBuilders.VERTICAL_ALIGN_BOTTOM)
                    .setModifiers(
                        ModifiersBuilders.Modifiers.Builder()
                            .setPadding(ModifiersBuilders.Padding.Builder().setBottom(dp(16f)).build()).build(),
                    )
                    .addContent(
                        LayoutElementBuilders.Column.Builder()
                            .setModifiers(
                                // The same dark plate the map puts behind its text.
                                ModifiersBuilders.Modifiers.Builder()
                                    .setBackground(
                                        ModifiersBuilders.Background.Builder()
                                            .setColor(androidx.wear.protolayout.ColorBuilders.argb(Ink.plate.toArgb()))
                                            .setCorner(ModifiersBuilders.Corner.Builder().setRadius(dp(12f)).build())
                                            .build(),
                                    )
                                    .setPadding(ModifiersBuilders.Padding.Builder().setStart(dp(10f)).setEnd(dp(10f)).setTop(dp(3f)).setBottom(dp(4f)).build())
                                    .build(),
                            )
                            .apply {
                                alert?.let { addContent(warning(it)) }
                                meta.stormAt(now)?.let { addContent(text(it, 13f, 0xFFFF4FD8.toInt(), 3)) }
                            }
                            .addContent(
                                text(
                                    (if (meta.strongest == null) "No echo sample"
                                    else "${strongestText(meta, settings.speedUnit)} ${strongestUnit(meta, settings.speedUnit)}") + " $location",
                                    15f,
                                    Ink.TEXT.toInt(),
                                ),
                            )
                            .addContent(text(tileCaption(meta, now, settings.product), 12f,
                                if (radarAge(meta.scan, now) == RadarAge.Stale) 0xFFFFBE46.toInt() else Ink.QUIET.toInt()))
                            .build(),
                    )
                    .build(),
            )
        } else {
            root.setVerticalAlignment(LayoutElementBuilders.VERTICAL_ALIGN_CENTER)
            root.addContent(LayoutElementBuilders.Column.Builder()
                .apply { alert?.let { addContent(warning(it)) } }
                .addContent(text(if (lost) "No recent location\nOpen HookEcho" else "No current radar\nTap to check", 14f, Ink.TEXT.toInt())).build())
        }
        return root.addContent(tileTargets(packageName, zones)).build()
    }

    override fun onTileResourcesRequest(
        requestParams: RequestBuilders.ResourcesRequest,
    ): ListenableFuture<ResourceBuilders.Resources> {
        val png = Snapshot.png(this, requestParams.version)
        val res = ResourceBuilders.Resources.Builder().setVersion(requestParams.version)
        if (png != null) {
            res.addIdToImageMapping(
                IMAGE,
                ResourceBuilders.ImageResource.Builder()
                    .setInlineResource(
                        ResourceBuilders.InlineImageResource.Builder()
                            .setData(png.readBytes())
                            .setWidthPx(Snapshot.SIZE)
                            .setHeightPx(Snapshot.SIZE)
                            // Undefined = an encoded image (our PNG); the tile host decodes it.
                            .setFormat(ResourceBuilders.IMAGE_FORMAT_UNDEFINED)
                            .build(),
                    )
                    .build(),
            )
        }
        return done(res.build())
    }

    /** The warning in force, or in smaller words that there was none at the last check, or that there was no check. */
    private fun warning(w: WarningCoverage) = when (w.state) {
        WarningState.Warned -> text("⚠ ${w.line}", 13f, NwsAlerts.color(w.line))
        WarningState.Clear -> text(w.line, 11f, Ink.QUIET.toInt())
        else -> text(w.line, 11f, Ink.CAUTION.toInt())
    }

    private fun text(s: String, size: Float, color: Int, lines: Int = 2) = LayoutElementBuilders.Text.Builder()
        .setText(s)
        .setMaxLines(lines)
        .setFontStyle(
            LayoutElementBuilders.FontStyle.Builder().setSize(sp(size)).setColor(argb(color)).build(),
        )
        .build()

    private fun <T : Any> done(value: T): ListenableFuture<T> =
        CallbackToFutureAdapter.getFuture { it.set(value); "tile" }

    private companion object {
        const val IMAGE = "radar"
    }
}

/** "KTLX · REF · 4 min ago" under the tile's number; "REF, not CC" when the product [chosen] has no strength to show. */
fun tileCaption(meta: Snapshot.Meta, now: Instant, chosen: Product = meta.product): String {
    val age = Duration.between(meta.scan, now).toMinutes().coerceAtLeast(0)
    val prefix = when (radarAge(meta.scan, now)) {
        RadarAge.Current -> ""
        RadarAge.Delayed -> "Delayed · "
        RadarAge.Stale -> "STALE · "
        RadarAge.Expired -> return "${meta.site} · Expired"
    }
    return "$prefix${meta.site} · ${meta.shown}${if (chosen == meta.product) "" else ", not ${chosen.short}"} · $age min ago"
}
