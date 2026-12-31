package io.hookecho.HookEcho.wear

import android.content.ComponentName
import android.content.Context
import androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
import java.time.Instant
import org.json.JSONArray
import org.json.JSONObject

/** A warning found by a check, and when it stops. */
internal data class PointWarning(val event: String, val until: Instant, val alertId: String? = null)

/** How long one check speaks for a place. */
internal const val WARNING_LIFETIME = 900L

/** One answer from the NWS for one point: every warning in force there when it was asked for, worst first. */
internal data class PointCheck(val checked: Instant, val lat: Double, val lon: Double, val warnings: List<PointWarning>) {
    /** A fix wanders by metres and is good to a kilometre or two: that is still the same place. */
    fun covers(home: DoubleArray) = MapMath.km(lat, lon, home[0], home[1]) <= SAME_PLACE_KM

    fun json(): String = JSONObject().put("checked", checked.toEpochMilli()).put("lat", lat).put("lon", lon)
        .put("warnings", JSONArray(warnings.map {
            JSONObject().put("event", it.event).put("until", it.until.epochSecond).put("id", it.alertId ?: "")
        })).toString()

    companion object {
        const val SAME_PLACE_KM = 1.0

        /** The warnings in [alerts] that still stand at [now]. One with no end given stands until the next check. */
        fun of(alerts: List<Alert>, checked: Instant, home: DoubleArray, now: Instant) = PointCheck(checked, home[0], home[1],
            NwsAlerts.rank(alerts).filter { it.event.endsWith("Warning") && !it.ended && (it.expires ?: Instant.MAX) > now }
                .map { PointWarning(it.event, it.expires ?: checked.plusSeconds(WARNING_LIFETIME), it.id) })

        /** All or nothing: a lost warning must not leave a clear answer behind. */
        fun parse(text: String): PointCheck? = runCatching {
            val o = JSONObject(text)
            val rows = o.getJSONArray("warnings")
            PointCheck(Instant.ofEpochMilli(o.getLong("checked")), o.getDouble("lat"), o.getDouble("lon"), List(rows.length()) { i ->
                rows.getJSONObject(i).let { PointWarning(it.getString("event"), Instant.ofEpochSecond(it.getLong("until")), it.getString("id")) }
            })
        }.getOrNull()
    }
}

/** Only [Clear] says that the NWS was asked about this place lately and had no warning for it. */
internal enum class WarningState { Warned, Clear, Overdue, Moved, Unchecked, NoPlace }

/** What can be said about warnings at "me" for one stretch of time, up to [until]. */
internal data class WarningCoverage(
    val state: WarningState,
    val checked: Instant? = null,
    /** In force; when [WarningState.Overdue], the last one known, whose own time has not run out. */
    val warning: PointWarning? = null,
    val until: Instant? = null,
) {
    val needsCheck get() = state == WarningState.Overdue || state == WarningState.Moved || state == WarningState.Unchecked

    /** One line for a tile. */
    val line: String get() = when (state) {
        WarningState.Warned -> warning!!.event
        WarningState.Clear -> "No warnings · ${WatchTime.time(checked!!)}"
        WarningState.Overdue -> (warning?.let { "${it.event} · " } ?: "Warnings ") + "not checked since ${WatchTime.day(checked!!)}"
        WarningState.Moved -> "Warnings not checked here"
        WarningState.Unchecked -> "Warnings not checked"
        WarningState.NoPlace -> "No location for warnings"
    }

    fun reading(home: DoubleArray?): FaceReading {
        val place = home?.let { " at " + formatPoint(it[0], it[1]) }.orEmpty()
        fun missing(long: String) = FaceReading(ReadingState.Missing, "No data", "Warning", long, "NWS warnings",
            "NWS warnings unavailable. $long.")
        return when (state) {
            WarningState.Warned -> WatchTime.time(checked!!).let {
                FaceReading(ReadingState.Reading, "Warning", "NWS", warning!!.event, "NWS · $it", "NWS ${warning.event}$place. Checked $it.")
            }
            WarningState.Clear -> WatchTime.time(checked!!).let {
                FaceReading(ReadingState.Clear, "None", "Warning", "None · $it", "NWS warnings", "No NWS warning$place when checked at $it.")
            }
            WarningState.Overdue -> WatchTime.day(checked!!).let {
                FaceReading(ReadingState.Stale, "Stale", "Warning", "Unchecked since $it", warning?.let { w -> "Last: ${w.event}" } ?: "NWS warnings",
                    "NWS warnings$place not checked since $it." + warning?.let { w -> " Then in force: ${w.event}." }.orEmpty())
            }
            WarningState.Moved -> missing("Moved since last check")
            WarningState.Unchecked -> missing("Not checked yet")
            WarningState.NoPlace -> missing("No recent location")
        }
    }
}

/** The last check beside where "me" is now and how long that position holds: enough to say what a face or tile shows, and when it changes. */
internal data class WarningView(val check: PointCheck?, val home: DoubleArray?, val placeUntil: Instant? = null) {
    fun at(now: Instant): WarningCoverage {
        if (home == null || placeUntil != null && placeUntil <= now) return WarningCoverage(WarningState.NoPlace)
        // A check from the future was made before the clock was set back.
        if (check == null || check.checked > now) return WarningCoverage(WarningState.Unchecked, until = placeUntil)
        if (!check.covers(home)) return WarningCoverage(WarningState.Moved, until = placeUntil)
        val end = check.checked.plusSeconds(WARNING_LIFETIME)
        val live = check.warnings.firstOrNull { it.until > now }
        fun first(vararg t: Instant?) = t.filterNotNull().minOrNull()
        return when {
            now >= end -> WarningCoverage(WarningState.Overdue, check.checked, live, first(live?.until, placeUntil))
            live != null -> first(live.until, end, placeUntil)!!.let {
                WarningCoverage(WarningState.Warned, check.checked, live.copy(until = it), it)
            }
            check.warnings.isEmpty() -> WarningCoverage(WarningState.Clear, check.checked, until = first(end, placeUntil))
            // What it found has run out, which is not the same as having found nothing.
            else -> WarningCoverage(WarningState.Overdue, check.checked, until = placeUntil)
        }
    }

    /** Every state it passes through by itself from [now] on, back to back; the last has no end. */
    fun from(now: Instant): List<WarningCoverage> = generateSequence(at(now)) { it.until?.let(::at) }.toList()
}

/** The NWS warning at "me", none, or that nobody has looked lately: read from the last check, and stepping to stale by itself. */
class WarningComplication : StatefulComplication() {
    override val code = 93
    override val screen = MapActivity.SCREEN_ALERTS
    override val icon: Int? = null
    override val example = FaceReading(ReadingState.Reading, "Warning", "NWS", "Flood Warning", "NWS · 4:05 pm", "NWS Flood Warning")

    override fun slots(now: Instant): List<FaceSlot> {
        val view = view(this)
        val all = view.from(now)
        if (all.first().needsCheck) RefreshWorker.requestStale(this)
        return all.map { FaceSlot(it.reading(view.home), it.until) }
    }

    companion object {
        private const val CACHE = "nws_point_warning"
        /** Older versions kept only a warning's name, which cannot tell "none" from "not checked". Those keys are not read. */
        private const val CHECK = "check"

        private fun last(context: Context) =
            context.getSharedPreferences(CACHE, Context.MODE_PRIVATE).getString(CHECK, null)?.let(PointCheck::parse)

        internal fun view(context: Context): WarningView {
            val app = context.applicationContext
            val settings = WatchSettings.load(app)
            val fix = if (settings.locationMode == LocationMode.Auto) currentFix(app) else null
            return WarningView(last(app), settings.home(fix?.let { doubleArrayOf(it.lat, it.lon) }),
                fix?.let { Instant.ofEpochMilli(it.measured + 900_000) })
        }

        /** The warning known to be in force at "me" now. Null is not an all-clear: see [view]. */
        internal fun current(context: Context): PointWarning? =
            view(context).at(Instant.now()).takeIf { it.state == WarningState.Warned }?.warning

        fun refresh(context: Context) {
            runCatching { androidx.wear.tiles.TileService.getUpdater(context).requestUpdate(RadarTileService::class.java) }
            runCatching {
                ComplicationDataSourceUpdateRequester.create(context, ComponentName(context, WarningComplication::class.java))
                    .requestUpdateAll()
            }
            PinTile.refresh(context)
            // The map calls this when the home point moves, which moves the storm distance too.
            NearestStormComplication.refresh(context)
        }

        /** Ask the NWS about "me". False when it could not be reached; true too when there is no place to ask about. */
        internal fun check(context: Context, fetch: (String) -> List<Alert>? = NwsAlerts::fetch): Boolean {
            val home = view(context).home ?: return true
            val url = NwsAlerts.pointUrl(home[0], home[1])
            val requested = Instant.now()
            publish(context, url, fetch(url) ?: return false, requested)
            return true
        }

        @Synchronized
        fun publish(context: Context, pointUrl: String, alerts: List<Alert>, requested: Instant) {
            // A worker and the open map can finish out of order. Check the current
            // point and preferences after the fetch, before either surface sees it.
            val home = view(context).home ?: return
            val asked = pointUrl.substringAfter("point=").split(',').mapNotNull { it.toDoubleOrNull() }.takeIf { it.size == 2 } ?: return
            val now = Instant.now()
            if (requested > now || requested <= now.minusSeconds(WARNING_LIFETIME)) return
            val check = PointCheck.of(alerts, requested, asked.toDoubleArray(), now)
            if (!check.covers(home)) return
            // A later answer wins, but only one about this place.
            last(context)?.let { if (it.covers(home) && it.checked in requested..now) return }
            context.getSharedPreferences(CACHE, Context.MODE_PRIVATE).edit().clear().putString(CHECK, check.json()).apply()
            runCatching { WarningNotifier.check(context, WatchSettings.load(context), alerts.filter { !it.ended && (it.expires ?: Instant.MAX) > now }) }
            refresh(context)
        }
    }
}
