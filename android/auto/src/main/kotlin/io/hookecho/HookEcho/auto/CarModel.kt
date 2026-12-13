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
    val alerts: List<CarAlert>? = null,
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
    fun stormText(): String? {
        val p = position ?: return null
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

    /** "3 alerts · Winter Storm Warning", "No alerts here", or why there are none to show. */
    fun alertsText(): String {
        val a = alerts ?: return if (position == null) "Alerts need your location" else "Checking alerts…"
        if (a.isEmpty()) return "No active alerts here"
        val n = if (a.size == 1) "1 alert" else "${a.size} alerts"
        return "$n · ${a.first().event}"
    }

    // DoubleArray has identity equality; compare by value so the screen does not redraw for nothing.
    override fun equals(other: Any?): Boolean = other is CarModel &&
        site == other.site && product == other.product && view == other.view &&
        following == other.following && position.contentEqualsNullable(other.position) &&
        scan == other.scan && strongest == other.strongest && alerts == other.alerts && storms == other.storms &&
        problem == other.problem && loading == other.loading

    override fun hashCode(): Int = listOf(site, product, view, scan, strongest, alerts, storms, problem).hashCode()

    companion object {
        const val NEAR_KM = 15.0
        const val STORM_KM = 10.0
        const val TVS_KM = 40.0
        const val STALE_MIN = 15L
        const val DEFAULT_ZOOM = 8.0

        private fun DoubleArray?.contentEqualsNullable(o: DoubleArray?) =
            if (this == null) o == null else o != null && contentEquals(o)
    }
}
