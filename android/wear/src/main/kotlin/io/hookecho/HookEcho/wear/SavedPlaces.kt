package io.hookecho.HookEcho.wear

import android.content.Context
import androidx.compose.runtime.*
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Text
import org.json.JSONArray
import java.util.Locale

/** Local to the watch. A saved radar view never implicitly replaces the alert location. */
internal data class SavedPlace(val radar: String, val lat: Double, val lon: Double, val zoom: Double) {
    val point get() = "%.3f, %.3f".format(Locale.ROOT, lat, lon)

    companion object {
        const val LIMIT = 12
        fun encode(items: List<SavedPlace>): String = JSONArray().apply {
            items.take(LIMIT).forEach { put(JSONArray(listOf(it.radar, it.lat, it.lon, it.zoom))) }
        }.toString()

        fun decode(json: String, sites: List<Site>): List<SavedPlace> {
            val rows = runCatching { JSONArray(json) }.getOrNull() ?: return emptyList()
            return (0 until minOf(rows.length(), LIMIT)).mapNotNull { i ->
                val a = rows.optJSONArray(i) ?: return@mapNotNull null
                val p = SavedPlace(a.optString(0), a.optDouble(1), a.optDouble(2), a.optDouble(3))
                p.takeIf { it.lat in -85.1..85.1 && it.lon in -180.0..180.0 &&
                    it.zoom in MapMath.MIN_ZOOM..WATCH_MAX_ZOOM && sites.any { site -> site.id == p.radar } }
            }.distinctBy { it.radar to it.point }
        }

        fun store(context: Context) = context.getSharedPreferences("radar_places", Context.MODE_PRIVATE)
    }
}

internal fun savedRows(items: List<SavedPlace>, candidate: SavedPlace, sites: List<Site>,
    save: () -> Unit, open: (SavedPlace) -> Unit): List<Row> {
    val rows = mutableListOf<Row>({ ListHeader { Text("Saved places") } })
    val existing = items.firstOrNull { it.radar == candidate.radar && it.point == candidate.point }
    rows += {
        when {
            existing != null -> ValueChip("Already saved", existing.point) { open(existing) }
            items.size < SavedPlace.LIMIT -> ValueChip("Save · ${candidate.radar}", candidate.point, save)
            else -> Text("12 saved · remove one to add another")
        }
    }
    for (p in items) {
        val site = sites.firstOrNull { it.id == p.radar } ?: continue
        val distance = MapMath.km(site.lat, site.lon, p.lat, p.lon)
        val label = if (distance < 1) site.city else "%.0f km %s of %s".format(distance, compass(site.lat, site.lon, p.lat, p.lon), site.id)
        rows += { ValueChip(label, p.point) { open(p) } }
    }
    return rows
}

@Composable
internal fun PlaceActions(place: SavedPlace, dismiss: () -> Unit, show: () -> Unit,
    forecast: () -> Unit, stations: () -> Unit, remove: () -> Unit, today: () -> Unit) {
    var confirming by remember(place) { mutableStateOf(false) }
    SwipeToDismissBox(onDismissed = dismiss) { behind ->
        if (behind) return@SwipeToDismissBox
        val rows = mutableListOf<Row>(
            { ListHeader { Text(place.point) } },
            { ValueChip("Show radar", "${place.radar} · fixed view", show) },
            { ValueChip("Today", "Hourly · rain · daily", today) },
            { ValueChip("Forecast here", "Point models", forecast) },
            { ValueChip("Observations", "Nearby METARs", stations) },
            { ValueChip(if (confirming) "Keep place" else "Remove place", place.radar) { confirming = !confirming } },
        )
        if (confirming) rows += { ValueChip("Confirm removal", place.point, remove) }
        WatchList(rows)
    }
}
