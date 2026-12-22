package io.hookecho.HookEcho.wear

import java.util.Locale
import io.hookecho.HookEcho.PointLink
import kotlin.math.pow
import kotlin.math.abs
import kotlin.math.floor
import org.json.JSONObject

/** Only fields that can be viewed at the selected time without another configuration step. */
internal fun mapProducts(source: String, volume: JSONObject? = null): List<String> =
    when (source) {
        "storm" -> PointLink.storm
        "goes" -> listOf("ir")
        "mrms" -> listOf("refc", "low", "lowest") + PointLink.rain
        "hrrr15" -> listOf("refc")
        "l2" ->
            fields.keys.filter { it != "srv" && cuts(volume, it).isNotEmpty() } +
                if (cuts(volume, "REF").size >= 3) listOf("vil", "etop") else emptyList()
        "hrrr",
        "rap",
        "nam-nest" ->
            listOf("refc", "temp", "dew", "cape", "srh", "pressure") +
                if (source == "hrrr") listOf("wind", "gust", "snow") else emptyList()
        else -> emptyList()
    }

internal fun WeatherKey.switchField(product: String, volume: JSONObject?): WeatherKey {
    require(product in mapProducts(source, volume))
    // Delayed Pass 2 totals and live radar do not share a timeline anchor.
    if (source == "mrms" && accumulation != (product in PointLink.accumulation))
        return copy(field = product, run = 0, lead = 0)
    if (source != "l2") return copy(field = product)
    val elevation = cuts(volume, field).firstOrNull { it.first == lead }?.second
    val tilt = cuts(volume, product).minByOrNull { abs(it.second - (elevation ?: 0.0)) }
    return copy(field = product, lead = tilt?.first ?: 0)
}

internal fun WeatherKey.positionLabel(): String =
    when {
        source == "l2" -> site
        run == 0L -> "Latest"
        accumulation -> if (lead == 0) "End time" else "−${-lead / 60} h"
        history -> if (lead == 0) "Anchor" else "−${-lead} min"
        lead % 60 == 0 -> "F+${lead/60}h"
        lead < 60 -> "F+${lead}m"
        else -> "F+${lead / 60}h ${lead % 60}m"
    }

/**
 * Read the indexed raster directly. The calibrated phone probe is independent of this
 * approximation.
 */
internal fun WeatherKey.sampleLabel(codes: ByteArray, at: View, body: JSONObject): String {
    val p = MapMath.toScreen(view, at.lat, at.lon, 0, 0)
    val width = span * MapMath.world(view.zoom)
    fun index(offset: Double) = floor((.5 + offset / width) * size).toInt()
    val x = index(p[0])
    val y = index(p[1])
    if (x !in 0 until size || y !in 0 until size) return "Outside frame"
    val code = codes[y * size + x].toInt() and 255
    if (storm && code != 0) {
        val layer = stormLayers.getValue(field)
        if (field == "lightning") return "CG activity"
        if (code == 1) return "<${layer.low} ${layer.unit}"
        if (code == 255) return "≥${layer.high.toInt()} ${layer.unit}"
    }
    if (rainfall && code != 0) {
        val min = body.getDouble("min")
        val max = body.getDouble("max")
        val value = min * (max / min).pow((code - 2) / 253.0)
        val amount = when (code) {
            1 -> "<$min"
            255 -> "≥${max.toInt()}"
            else -> "≈" + String.format(Locale.US, "%.2f", value)
        }
        return amount + " " + body.getString("unit")
    }
    if (code < 2) return if (code == 1) "Folded" else "No sample"
    val min = body.getDouble("min")
    val step = (body.getDouble("max") - min) / 253
    val value = min + (code - 2) * step
    val format =
        when {
            step >= 1 -> "%.0f"
            step >= .1 -> "%.1f"
            step >= .01 -> "%.2f"
            else -> "%.3f"
        }
    return "≈" + String.format(Locale.US, format, value) + " " + body.optString("unit")
}

internal fun WeatherKey.freshness(body: JSONObject, now: Long, cached: Boolean): String {
    val age = now - body.getLong(if (observed) "valid" else "run")
    val old =
        age >
            when {
                accumulation -> 4 * 3600L
                observed -> 900L
                source == "nam-nest" -> 12 * 3600L
                else -> 6 * 3600L
            }
    return when {
        old && observed -> "Old "
        old -> "Old run "
        cached -> "Saved "
        else -> ""
    }
}

/** Frames arrive newest first for MRMS, oldest first for forecast grids. */
internal class LoopCursor(observed: Boolean) {
    private var direction = if (observed) -1 else 1
    private var index = 0

    fun advance(count: Int, bounce: Boolean): Int {
        require(count > 0)
        if (count == 1) {
            index = 0
            return index
        }
        if (bounce && index + direction !in 0 until count) direction = -direction
        index = Math.floorMod(index + direction, count)
        return index
    }
}

/** A shortcut stores a product only. Resolve location, run and lead when it is opened. */
internal data class MapShortcut(val source: String, val field: String) {
    val id
        get() = "$source/$field"

    val name
        get() = if (source == "goes") "GOES" else modelNames[source] ?: "MRMS"

    fun open(view: View, site: String) = WeatherKey(view, site, source, field)

    companion object {
        fun parse(id: String?): MapShortcut? {
            if (id == null) return null
            val source = id.substringBefore('/')
            val field = id.substringAfter('/', "")
            if (source == "l2" || field !in mapProducts(source)) return null
            return MapShortcut(source, field)
        }
    }
}

internal const val ANALYSIS_PREFS = "analysis_controls"
