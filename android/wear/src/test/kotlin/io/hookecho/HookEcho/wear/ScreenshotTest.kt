package io.hookecho.HookEcho.wear

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.ComposeView
import androidx.wear.compose.material.MaterialTheme
import app.cash.paparazzi.DeviceConfig
import app.cash.paparazzi.Paparazzi
import com.android.resources.Density
import com.android.resources.ScreenRound
import org.junit.Rule
import org.junit.Test
import java.time.Instant

/**
 * The watch screens rendered off-device on a large round watch (456 × 456 px at 2× — the class
 * of the Pixel Watch 45 mm; no emulator is needed). The map is drawn from a real KATX N0B scan
 * (2026-12-09 17:27:21Z) rasterised by the same Rust code the watch runs
 * (`cargo run -p hookecho-lite --example watch_frame`), over real USGS tiles. `recordPaparazziRelease`
 * writes the images to `src/test/snapshots`.
 */
class ScreenshotTest {
    @get:Rule
    val paparazzi = Paparazzi(
        deviceConfig = DeviceConfig.WEAR_OS_SMALL_ROUND.copy(
            screenWidth = 456,
            screenHeight = 456,
            xdpi = 320,
            ydpi = 320,
            density = Density.XHIGH,
            screenRound = ScreenRound.ROUND,
        ),
        theme = "android:Theme.DeviceDefault",
    )

    private val katx = Site("KATX", "Seattle", "WA", 48.1946, -122.4957)
    private val view = View(47.75, -122.25, 8.5)

    private fun res(name: String): Bitmap? =
        javaClass.getResourceAsStream(name)?.use { BitmapFactory.decodeStream(it) }

    /**
     * Render on the round screen, [settleMs] into the composition: a scrolling list positions its
     * items in an effect after the first frame, so a single frame at time zero shows none.
     */
    private fun round(settleMs: Long = 0, content: @androidx.compose.runtime.Composable () -> Unit) {
        val view = ComposeView(paparazzi.context).apply {
            setContent {
                MaterialTheme {
                    Box(Modifier.fillMaxSize().clip(CircleShape)) { content() }
                }
            }
        }
        paparazzi.snapshot(view, offsetMillis = settleMs)
    }

    @Test
    fun mapWithReadingOverTopo() {
        val frame = res("/katx_n0b_20261209_172721.png")!!
        val loop = Loop(katx, Product.Reflectivity, view, 456, 456, listOf(frame), listOf(Instant.parse("2026-12-09T17:27:21Z")))
        round {
            MapFace(
                settings = WatchSettings(),
                site = katx,
                here = doubleArrayOf(47.61, -122.33),
                view = view,
                loop = loop,
                frame = 0,
                tile = { _, z, x, y -> res("/tiles/${z}_${x}_$y.jpg") },
                tilesVersion = 0,
                reading = Offset(330f, 300f) to "37.5 dBZ\n${whereText(MapMath.fromScreen(view, 330.0, 300.0, 456, 456), doubleArrayOf(47.61, -122.33), katx)}",
                status = "",
                onSettings = {},
                onToggleLoop = {},
                now = Instant.parse("2026-12-09T17:38:21Z"),
                clockText = "5:38",
                alerts = WatchAlerts(area = alerts),
            )
        }
    }

    @Test
    fun radarSettings() {
        round {
            WatchList(settingsRows(WatchSettings(), katx, {}, {}, LocationActions(), {}, here = doubleArrayOf(47.61, -122.33)), static = true)
        }
    }

    // Real NWS alerts for Washington (2026-12-10): the Mason County Flood Warning polygon and twelve
    // zone-based alerts.
    private val alerts = NwsAlerts.parse(java.io.File("src/test/resources/nws_alerts_wa_20261210.json").readText())

    @Test
    fun locationSettings() {
        val manual = WatchSettings(locationMode = LocationMode.Manual, homeLat = 47.61, homeLon = -122.33)
        round {
            WatchList(settingsRows(manual, katx, {}, {}, LocationActions(), {}, alertCount = 13).drop(9).take(5), static = true)
        }
    }

    @Test
    fun mapWithWarningPolygon() {
        // Centred on the Mason County Flood Warning, radar off screen, no basemap: the polygon alone.
        round {
            MapFace(
                settings = WatchSettings(basemap = Basemap.None),
                site = katx,
                here = doubleArrayOf(47.31, -123.18),
                view = View(47.31, -123.2, 10.5),
                loop = null,
                frame = 0,
                tile = { _, _, _, _ -> null },
                tilesVersion = 0,
                reading = null,
                status = "",
                onSettings = {},
                onToggleLoop = {},
                now = Instant.parse("2026-12-10T18:00:00Z"),
                clockText = "10:00",
                alerts = WatchAlerts(here = alerts.filter { NwsAlerts.contains(it, 47.31, -123.18) }, area = alerts),
            )
        }
    }

    @Test
    fun alertsList() {
        round { WatchList(alertRows(WatchAlerts(area = alerts), Instant.parse("2026-12-10T18:00:00Z")) {}, static = true) }
    }

    @Test
    fun sitePicker() {
        val sites = Sites.parse(java.io.File("../../site/src/data/nexrad-sites.json").readText())
        round {
            WatchList(siteRows(sites, doubleArrayOf(47.61, -122.33), "KATX") {}, static = true)
        }
    }
}
