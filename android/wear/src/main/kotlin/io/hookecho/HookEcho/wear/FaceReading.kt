package io.hookecho.HookEcho.wear

import android.app.PendingIntent
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.drawable.Icon
import androidx.wear.watchface.complications.data.*
import androidx.wear.watchface.complications.datasource.ComplicationDataTimeline
import androidx.wear.watchface.complications.datasource.ComplicationRequest
import androidx.wear.watchface.complications.datasource.SuspendingTimelineComplicationDataSourceService
import androidx.wear.watchface.complications.datasource.TimeInterval
import androidx.wear.watchface.complications.datasource.TimelineEntry
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.time.Duration
import java.time.Instant

/** Why a slot reads as it does. Only [Clear] says that usable data showed nothing. */
internal enum class ReadingState { Reading, Clear, Stale, Missing }

internal data class FaceReading(
    val state: ReadingState,
    /** At most seven characters, the short-text guideline. */
    val short: String,
    val title: String,
    val long: String,
    val longTitle: String,
    /** The whole reading with its place, source and time, for TalkBack. */
    val description: String,
    val sampleAt: Long? = null,
    /** The [Snapshot] frame a picture slot shows with it; without one the slot shows [short]. */
    val frame: String? = null,
)

/** A reading and the moment it stops being true; null when only new data can change it. */
internal data class FaceSlot(val reading: FaceReading, val until: Instant?)

/** The same slots as long as the place they are about is known: a distance from an old fix is not from "me". */
internal fun List<FaceSlot>.whilePlaced(placeUntil: Instant?): List<FaceSlot> {
    placeUntil ?: return this
    val cut = indexOfFirst { it.until == null || it.until > placeUntil }.takeIf { it >= 0 } ?: return this
    // Already stale or missing by then, and for a better reason.
    if (this[cut].until == null) return this
    val r = this[cut].reading
    return take(cut) + this[cut].copy(until = placeUntil) + FaceSlot(FaceReading(ReadingState.Missing, "No data", r.title,
        "No recent location", r.longTitle, "${r.longTitle}. No recent location. Open HookEcho to find it."), null)
}

/** When the watch's own fix stops standing for "me"; null when "me" is set by hand or off. */
internal fun placeUntil(context: android.content.Context): Instant? =
    if (WatchSettings.load(context).locationMode != LocationMode.Auto) null
    else currentFix(context)?.let { Instant.ofEpochMilli(it.measured + 900_000) }

/**
 * A complication that says whether it is missing, stale or clear. The slots run back to back from
 * the request. The first is the default data, so a face without timeline support blanks it at
 * its expiry. Other faces step through the rest, ending on Stale, without another request.
 */
abstract class StatefulComplication : SuspendingTimelineComplicationDataSourceService() {
    protected abstract val code: Int
    protected abstract val screen: String
    protected abstract val icon: Int?
    internal abstract val example: FaceReading

    /** Read caches only, off the main thread. */
    internal abstract fun slots(now: Instant): List<FaceSlot>

    override suspend fun onComplicationRequest(request: ComplicationRequest): ComplicationDataTimeline? {
        val slots = withContext(Dispatchers.IO) { slots(Instant.now()) }
        val type = request.complicationType
        val first = render(type, slots.first().reading, slots.first().until, true) ?: return null
        val later = slots.zipWithNext { a, b ->
            val from = requireNotNull(a.until)
            TimelineEntry(
                TimeInterval(from, b.until ?: from.plus(LAST)),
                requireNotNull(render(type, b.reading, b.until, true)),
            )
        }
        return ComplicationDataTimeline(first, later)
    }

    override fun getPreviewData(type: ComplicationType) = render(type, example, null, false)

    private fun render(type: ComplicationType, r: FaceReading, until: Instant?, active: Boolean): ComplicationData? {
        fun text(s: String) = PlainComplicationText.Builder(s).build()
        val image = icon?.let { MonochromaticImage.Builder(Icon.createWithResource(this, it)).build() }
        val valid = if (until == null) TimeRange.ALWAYS else TimeRange.before(until)
        val tap = if (!active) null else PendingIntent.getActivity(this, code,
            Intent(this, MapActivity::class.java)
                .setAction("$packageName.complication.$code")
                .putExtra(MapActivity.EXTRA_SCREEN, screen)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        return when (type) {
            ComplicationType.SHORT_TEXT -> ShortTextComplicationData.Builder(text(r.short), text(r.description))
                .setTitle(text(r.title)).setMonochromaticImage(image)
                .setValidTimeRange(valid).setTapAction(tap).build()
            ComplicationType.LONG_TEXT -> LongTextComplicationData.Builder(text(r.long), text(r.description))
                .setTitle(text(r.longTitle)).setMonochromaticImage(image)
                .setValidTimeRange(valid).setTapAction(tap).build()
            ComplicationType.SMALL_IMAGE -> SmallImageComplicationData.Builder(
                SmallImage.Builder(Icon.createWithBitmap(r.frame?.let(::frame) ?: words(r.short)), SmallImageType.PHOTO).build(), text(r.description))
                .setValidTimeRange(valid).setTapAction(tap).build()
            else -> null
        }
    }

    private fun frame(generation: String) = Snapshot.png(this, generation)?.let { BitmapFactory.decodeFile(it.path) }

    /** A picture slot has no text of its own, so what it cannot show is drawn as words. */
    private fun words(short: String) = Bitmap.createBitmap(128, 128, Bitmap.Config.ARGB_8888).also {
        val pen = Paint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER; textSize = 30f; color = Ink.CAUTION.toInt() }
        Canvas(it).apply { drawColor(android.graphics.Color.BLACK); drawText(short, 64f, 74f, pen) }
    }

    private companion object {
        /** Timeline entries need an end. The final state holds until new data for all practical purposes. */
        val LAST: Duration = Duration.ofDays(30)
    }
}
