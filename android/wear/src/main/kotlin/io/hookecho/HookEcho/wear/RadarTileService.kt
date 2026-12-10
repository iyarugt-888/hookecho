package io.hookecho.HookEcho.wear

import androidx.concurrent.futures.CallbackToFutureAdapter
import androidx.wear.protolayout.ActionBuilders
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
    override fun onTileRequest(requestParams: RequestBuilders.TileRequest): ListenableFuture<TileBuilders.Tile> {
        val meta = Snapshot.meta(this)
        val png = Snapshot.png(this)
        if (meta == null || png == null) RefreshWorker.runNow(this)
        val settings = WatchSettings.load(this)
        val version = png?.lastModified()?.toString() ?: "none"
        val open = ModifiersBuilders.Clickable.Builder()
            .setId("open")
            .setOnClick(
                ActionBuilders.LaunchAction.Builder()
                    .setAndroidActivity(
                        ActionBuilders.AndroidActivity.Builder()
                            .setPackageName(packageName)
                            .setClassName(MapActivity::class.java.name)
                            .build(),
                    )
                    .build(),
            )
            .build()
        val root = LayoutElementBuilders.Box.Builder()
            .setWidth(expand())
            .setHeight(expand())
            .setModifiers(ModifiersBuilders.Modifiers.Builder().setClickable(open).build())
        if (meta != null && png != null) {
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
                    .addContent(
                        LayoutElementBuilders.Column.Builder()
                            .setModifiers(
                                ModifiersBuilders.Modifiers.Builder()
                                    .setPadding(ModifiersBuilders.Padding.Builder().setBottom(dp(18f)).build())
                                    .build(),
                            )
                            .apply {
                                meta.alert?.let { addContent(text("⚠ $it", 13f, NwsAlerts.color(it))) }
                                meta.storm?.let { addContent(text(it, 13f, 0xFFFF4FD8.toInt())) }
                            }
                            .addContent(
                                text(
                                    "${strongestText(meta, settings.speedUnit)} ${strongestUnit(meta, settings.speedUnit)} near you",
                                    15f,
                                    0xFFFFFFFF.toInt(),
                                ),
                            )
                            .addContent(text(tileCaption(meta, Instant.now()), 12f, 0xFFB0BEC5.toInt()))
                            .build(),
                    )
                    .build(),
            )
        } else {
            root.setVerticalAlignment(LayoutElementBuilders.VERTICAL_ALIGN_CENTER)
            root.addContent(text("HookEcho radar\nLoading the first scan…", 14f, 0xFFFFFFFF.toInt()))
        }
        val tile = TileBuilders.Tile.Builder()
            .setResourcesVersion(version)
            .setFreshnessIntervalMillis(settings.refreshMin * 60_000L)
            .setTileTimeline(TimelineBuilders.Timeline.fromLayoutElement(root.build()))
            .build()
        return done(tile)
    }

    override fun onTileResourcesRequest(
        requestParams: RequestBuilders.ResourcesRequest,
    ): ListenableFuture<ResourceBuilders.Resources> {
        val png = Snapshot.png(this)
        val res = ResourceBuilders.Resources.Builder().setVersion(png?.lastModified()?.toString() ?: "none")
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

    private fun text(s: String, size: Float, color: Int) = LayoutElementBuilders.Text.Builder()
        .setText(s)
        .setMaxLines(2)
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

/** "KTLX · REF · 4 min ago" under the tile's number. */
fun tileCaption(meta: Snapshot.Meta, now: Instant): String {
    val age = Duration.between(meta.scan, now).toMinutes().coerceAtLeast(0)
    return "${meta.site} · ${meta.product.short} · $age min ago"
}
