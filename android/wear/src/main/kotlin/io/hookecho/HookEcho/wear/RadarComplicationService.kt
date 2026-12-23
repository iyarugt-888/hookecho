package io.hookecho.HookEcho.wear

import android.app.PendingIntent
import android.content.Intent
import android.graphics.BitmapFactory
import android.graphics.drawable.Icon
import androidx.wear.watchface.complications.data.ComplicationData
import androidx.wear.watchface.complications.data.ComplicationType
import androidx.wear.watchface.complications.data.LongTextComplicationData
import androidx.wear.watchface.complications.data.NoDataComplicationData
import androidx.wear.watchface.complications.data.PlainComplicationText
import androidx.wear.watchface.complications.data.ShortTextComplicationData
import androidx.wear.watchface.complications.data.SmallImage
import androidx.wear.watchface.complications.data.SmallImageComplicationData
import androidx.wear.watchface.complications.data.SmallImageType
import androidx.wear.watchface.complications.datasource.ComplicationRequest
import androidx.wear.watchface.complications.datasource.SuspendingComplicationDataSourceService
import androidx.wear.watchface.complications.data.TimeRange
import java.time.Instant

/**
 * Watch-face complications from the [Snapshot]: the strongest echo near you as a short number
 * ("38 dBZ"), a long line with the site and age, or the radar picture itself. Tapping any of them
 * opens the map. They read the snapshot file only; the background refresh does the fetching.
 */
class RadarComplicationService : SuspendingComplicationDataSourceService() {
    override suspend fun onComplicationRequest(request: ComplicationRequest): ComplicationData? {
        val meta = Snapshot.meta(this) ?: return NoDataComplicationData()
        if (meta.origin == "Site" || !validRadarScan(meta.scan, Instant.now())) return NoDataComplicationData()
        return build(request.complicationType, meta, WatchSettings.load(this).speedUnit)
    }

    override fun getPreviewData(type: ComplicationType): ComplicationData? {
        val meta = Snapshot.Meta("KTLX", Product.Reflectivity, Instant.now().minusSeconds(240), 38f, 35.33, -97.28)
        return build(type, meta, SpeedUnit.Knots)
    }

    private fun build(type: ComplicationType, meta: Snapshot.Meta, unit: SpeedUnit): ComplicationData? {
        val tap = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MapActivity::class.java)
                .putExtra(MapActivity.EXTRA_SCREEN, MapActivity.SCREEN_RADAR)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val fix = if (meta.origin == "Auto") currentFix(this) ?: return NoDataComplicationData() else null
        val end = meta.scan.plusSeconds(RADAR_LIFETIME)
        val validity = TimeRange.before(fix?.let { minOf(end, Instant.ofEpochMilli(it.measured + 900_000L)) } ?: end)
        val number = strongestText(meta, unit)
        val units = strongestUnit(meta, unit)
        val line = "${meta.site}: $number $units within ${Snapshot.NEAR_KM.toInt()} km · " +
            WatchTime.time(meta.scan)
        val description = plain(line)
        return when (type) {
            ComplicationType.SHORT_TEXT -> ShortTextComplicationData.Builder(plain(number), description)
                .setTitle(plain(units))
                .setValidTimeRange(validity)
                .setTapAction(tap)
                .build()
            ComplicationType.LONG_TEXT -> LongTextComplicationData.Builder(plain(line), description)
                .setTitle(plain("Radar near you"))
                .setValidTimeRange(validity)
                .setTapAction(tap)
                .build()
            ComplicationType.SMALL_IMAGE -> {
                val png = Snapshot.png(this, meta.generation) ?: return NoDataComplicationData()
                val bmp = BitmapFactory.decodeFile(png.absolutePath) ?: return NoDataComplicationData()
                SmallImageComplicationData.Builder(
                    SmallImage.Builder(Icon.createWithBitmap(bmp), SmallImageType.PHOTO).build(),
                    description,
                ).setValidTimeRange(validity)
                .setTapAction(tap).build()
            }
            else -> null
        }
    }

    private fun plain(s: String) = PlainComplicationText.Builder(s).build()
}

private const val RADAR_LIFETIME = 30 * 60L

internal fun validRadarScan(scan: Instant, now: Instant) =
    radarAge(scan, now) != RadarAge.Expired
