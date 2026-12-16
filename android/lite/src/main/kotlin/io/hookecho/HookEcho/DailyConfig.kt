package io.hookecho.HookEcho

import kotlin.math.roundToInt
import org.json.JSONObject

/** Use the same millidegree coordinates as the HRRR background request. */
data class DailyPoint(val y: Int, val x: Int) {
    init {
        require(y in -90000..90000 && x in -180000..180000)
    }

    val lat
        get() = y / 1000.0

    val lon
        get() = x / 1000.0

    val key
        get() = "${y}_$x"

    val id
        get() = "w" + key.hashCode().toUInt().toString(16)

    fun request() = JSONObject().put("lat", lat).put("lon", lon).put("id", id)

    fun matches(o: JSONObject) =
        o.optString("id") == id && o.optDouble("lat") == lat && o.optDouble("lon") == lon

    companion object {
        fun of(lat: Double, lon: Double) =
            DailyPoint((lat * 1000).roundToInt(), (lon * 1000).roundToInt())
    }
}

data class DailyConfig(
    val point: DailyPoint,
    val minutes: Int,
    val revision: Long,
    val phone: String,
) {
    init {
        require(minutes in intervals && revision > 0 && phone.isNotBlank())
    }

    fun json() =
        point
            .request()
            .put("v", 1)
            .put("minutes", minutes)
            .put("revision", revision)
            .put("phone", phone)
            .toString()

    companion object {
        const val CONFIG = "/hookecho/daily/config"
        const val SNAPSHOT = "/hookecho/daily/snapshot/"
        val intervals = listOf(0, 30, 60, 120, 240, 360)

        fun parse(text: String?) =
            runCatching {
                    val o = JSONObject(requireNotNull(text))
                    require(o.getInt("v") == 1)
                    val p = DailyPoint.of(o.getDouble("lat"), o.getDouble("lon"))
                    require(p.matches(o))
                    DailyConfig(p, o.getInt("minutes"), o.getLong("revision"), o.getString("phone"))
                }
                .getOrNull()
    }
}
