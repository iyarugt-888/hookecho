package io.hookecho.HookEcho.auto

import io.hookecho.HookEcho.wear.MapMath
import io.hookecho.HookEcho.wear.Hydrometeor
import io.hookecho.HookEcho.wear.Product
import io.hookecho.HookEcho.wear.Site
import io.hookecho.HookEcho.wear.StormCells
import io.hookecho.HookEcho.wear.View
import io.hookecho.HookEcho.wear.compass
import io.hookecho.HookEcho.wear.compassName
import java.time.Duration
import java.time.Instant
import kotlin.math.ln

/**
 * What the car screen shows, kept apart from the Car App Library so it can be tested on the JVM.
 * [view] is the map; [following] means the map recentres on the car at each refresh until the
 * driver pans it.
 */
data class CarModel(
    val site: Site?,
    val product: Product = Product.Reflectivity,
    val view: View,
    val following: Boolean = true,
    val position: DoubleArray? = null,
    val scan: Instant? = null,
    /** Strongest echo within [NEAR_KM] of the car: dBZ, |m/s| for velocity or the highest CC; null = none. */
    val strongest: Float? = null,
    /** When [position] was measured; null counts as now. */
    val positionAt: Instant? = null,
    /** The alerts of the last check that worked, for near where the car is now; null = none has. */
    val alerts: List<CarAlert>? = null,
    /** When that check was, and whether one since then failed. */
    val alertsAt: Instant? = null,
    val alertsFailed: Boolean = false,
    /** The position that check was for. */
    val alertsFor: DoubleArray? = null,
    /** The radar's tracked storm cells (NST), drawn on the map; null before the first fetch. */
    val storms: StormCells? = null,
    val problem: String? = null,
    val loading: Boolean = true,
) {
    fun zoomIn() = copy(view = MapMath.zoomBy(view, 1.0))
    fun zoomOut() = copy(view = MapMath.zoomBy(view, -1.0))

    /** The host's scroll distances are the gesture's (old − new), so the map moves the other way. */
    fun scroll(distanceX: Float, distanceY: Float) =
        copy(view = MapMath.pan(view, -distanceX.toDouble(), -distanceY.toDouble()), following = false)

    /** Pinch about a focus point on a [width] × [height] surface, keeping that point still. */
    fun scale(focusX: Float, focusY: Float, factor: Float, width: Int, height: Int): CarModel {
        if (!(factor > 0f) || factor.isInfinite()) return this
        val before = MapMath.fromScreen(view, focusX.toDouble(), focusY.toDouble(), width, height)
        val zoomed = MapMath.zoomBy(view, ln(factor.toDouble()) / ln(2.0))
        val after = MapMath.toScreen(zoomed, before[0], before[1], width, height)
        val moved = MapMath.pan(zoomed, focusX - after[0], focusY - after[1])
        return copy(view = moved, following = false)
    }

    /** Back to the car (or the site when the position is unknown). */
    fun recentre(): CarModel {
        val p = position ?: site?.let { doubleArrayOf(it.lat, it.lon) } ?: return this
        return copy(view = view.copy(lat = p[0], lon = p[1]), following = true)
    }

    fun productName() = product.label

    /** "38 dBZ within 15 km", "42 kt within 15 km", or a plain "No echo". */
    fun nearText(): String {
        if (scan == null) return if (loading) "Loading radar…" else (problem ?: "No radar data")
        val v = strongest ?: return "No echo within ${NEAR_KM.toInt()} km"
        val value = when (product) {
            Product.Velocity -> "%.0f kt".format(v * 1.943844f)
            Product.Correlation -> "CC up to %.2f".format(v)
            Product.Reflectivity -> "%.0f dBZ".format(v)
            Product.Hydrometeor -> Hydrometeor.name(v.toInt()) ?: "Precipitation"
            Product.EchoTops -> "Tops to %.0f kft".format(v)
            Product.Vil -> "VIL up to %.0f kg/m²".format(v)
            Product.RainHour -> "%.2f in in the last hour".format(v)
            Product.RainTotal -> "%.2f in storm total".format(v)
        }
        return "$value within ${NEAR_KM.toInt()} km" + if (position == null) " of the radar" else ""
    }

    /** "KATX Seattle · Reflectivity · 4 min old", with a warning once the scan is stale. */
    fun statusText(now: Instant): String {
        val s = site ?: return "Finding the nearest radar…"
        val age = scan?.let { Duration.between(it, now).toMinutes().coerceAtLeast(0) }
        val ageText = when {
            age == null -> "no scan yet"
            age > STALE_MIN -> "$age min old, radar may be down"
            else -> "$age min old"
        }
        return "${s.id} ${s.city} · ${productName()} · $ageText"
    }

    /**
     * "Tornado vortex signature 12 km SW" for a TVS within [TVS_KM] of the car, else "Storm T3
     * reaches you in about 30 min, moving NE 38 kt" when a tracked cell's forecast passes within
     * [STORM_KM]; null otherwise, or with no position.
     */
    fun stormText(now: Instant): String? {
        val p = position ?: return null
        val storms = stormsNow(now)
        storms?.rotations?.filter { it.tornadic }
            ?.map { it to MapMath.km(p[0], p[1], it.lat, it.lon) }
            ?.filter { it.second <= TVS_KM }
            ?.minByOrNull { it.second }
            ?.let { (r, km) -> return "Tornado vortex signature %.0f km %s".format(km, compass(p[0], p[1], r.lat, r.lon)) }
        val a = storms?.heading(p[0], p[1], STORM_KM) ?: return null
        val c = a.cell
        val motion = c.towardDeg?.let { d -> c.speedKt?.let { ", moving ${compassName(d)} %.0f kt".format(it) } } ?: ""
        val time = if (a.minutes == 0) "is at your location" else "reaches you in about ${a.minutes} min"
        return "Storm ${c.id} $time$motion"
    }

    /**
     * After a check at [at], [found] = null when it failed. A failure keeps the last answer, marked,
     * unless the car has since left the place it was for.
     */
    fun checkedAlerts(at: DoubleArray?, fixAt: Instant?, found: List<CarAlert>?, checked: Instant): CarModel {
        val moved = copy(position = at, positionAt = fixAt)
        if (at == null) return moved.copy(alerts = null, alertsAt = null, alertsFor = null, alertsFailed = false)
        if (found != null) return moved.copy(alerts = found, alertsAt = checked, alertsFor = at, alertsFailed = false)
        val near = alertsFor?.let { MapMath.km(it[0], it[1], at[0], at[1]) <= ALERTS_KM } == true
        return moved.copy(alerts = alerts.takeIf { near }, alertsFailed = true)
    }

    /** The alerts still in effect: one can end between two checks. */
    fun current(now: Instant): List<CarAlert>? = alerts?.filter { !it.ended && it.expires?.isAfter(now) != false }

    /** "25 min" when the last fix is too old to call it where the car is; null otherwise. */
    fun oldFix(now: Instant): String? = positionAt?.takeIf { position != null }
        ?.let { Duration.between(it, now).toMinutes() }?.takeIf { it > OLD_FIX_MIN }?.let(::minutes)

    /** Why the alerts may not be the ones in effect here and now, or null when nothing says so. */
    fun alertsNote(now: Instant): String? {
        if (position == null) return null
        if (alertsFailed) {
            return if (alerts == null || alertsAt == null) "Trying again every 2 minutes"
            else "Last checked ${minutes(Duration.between(alertsAt, now).toMinutes().coerceAtLeast(0))} ago"
        }
        return oldFix(now)?.let { "For where you were $it ago" }
    }

    /** "3 alerts · Winter Storm Warning", "No active alerts here", or why that is not known. */
    fun alertsText(now: Instant): String {
        if (position == null) return "Alerts need your location"
        val a = current(now) ?: return if (alertsFailed) "Could not check alerts" else "Checking alerts…"
        // An old empty answer is not the all-clear.
        if (a.isEmpty()) return if (alertsFailed) "Could not check alerts" else "No active alerts" + if (oldFix(now) == null) " here" else ""
        val n = if (a.size == 1) "1 alert" else "${a.size} alerts"
        return "$n · ${a.first().event}"
    }

    /** The storm cells while they are recent enough to say where a storm is. */
    fun stormsNow(now: Instant): StormCells? =
        storms?.takeIf { s -> s.time?.let { Duration.between(it, now).toMinutes() <= STALE_MIN } != false }

    /** The last pane row, "title" to "text": where the car is when that is in doubt, else storms. */
    fun lastRow(now: Instant): Pair<String, String> {
        if (position == null) return "Location is off" to "Showing the radar site, not the car"
        oldFix(now)?.let { return "Location is old" to "Last known $it ago" }
        return "Storm tracks" to (stormText(now) ?: if (stormsNow(now) == null) "Not available now" else "None tracked toward you")
    }

    // DoubleArray has identity equality; compare by value so the screen does not redraw for nothing.
    override fun equals(other: Any?): Boolean = other is CarModel &&
        site == other.site && product == other.product && view == other.view &&
        following == other.following && position.contentEqualsNullable(other.position) &&
        scan == other.scan && strongest == other.strongest && alerts == other.alerts && positionAt == other.positionAt &&
        alertsAt == other.alertsAt && alertsFailed == other.alertsFailed && storms == other.storms &&
        problem == other.problem && loading == other.loading

    override fun hashCode(): Int = listOf(site, product, view, scan, strongest, alerts, storms, problem).hashCode()

    companion object {
        const val NEAR_KM = 15.0
        const val STORM_KM = 10.0
        const val TVS_KM = 40.0
        const val STALE_MIN = 15L
        /** Ten minutes on a highway is about 20 km, more than [NEAR_KM]. */
        const val OLD_FIX_MIN = 10L
        /** Alerts checked further away than this say nothing about here once a check fails. */
        const val ALERTS_KM = 10.0
        const val DEFAULT_ZOOM = 8.0

        private fun minutes(m: Long) = if (m < 120) "$m min" else "${m / 60} h"

        private fun DoubleArray?.contentEqualsNullable(o: DoubleArray?) =
            if (this == null) o == null else o != null && contentEquals(o)
    }
}
