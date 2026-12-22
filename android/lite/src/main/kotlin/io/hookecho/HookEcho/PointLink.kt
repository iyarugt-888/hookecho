package io.hookecho.HookEcho

import org.json.JSONObject

/** Small connected RPCs. The point payload itself keeps the Rust v1 schema. */
object PointLink {
    const val CAPABILITY = "hookecho_point_v2"
    const val REGIONAL = "hookecho_regional_v2"
    const val MAPS = "hookecho_maps_v1"
    const val STORM_CAPABILITY = "hookecho_storm_maps_v1"
    val storm = listOf("lightning", "mesh", "hailswath", "posh", "shi", "mrms-vil", "mrms-etop18", "mrms-etop50")
    const val GOES_CAPABILITY = "hookecho_goes_v1"
    const val RAIN_CAPABILITY = "hookecho_rain_v1"
    val accumulation = listOf("qpe1h", "qpe3h", "qpe6h", "qpe12h", "qpe24h")
    val rain = listOf("preciprate") + accumulation
    const val DAILY="daily-weather"
    const val DAILY_CAPABILITY="hookecho_daily_v1"
    const val ASSET = "/hookecho/v2/frame/"
    const val MAX_FRAME = 384 * 1024
    val weather = setOf(DAILY, "wpc", "map-frame", "map-probe", "map-manifest", "sounding", "spc")
    const val REQUEST = "/hookecho/v2/request"
    const val RESPONSE = "/hookecho/v2/response"
    const val CANCEL = "/hookecho/v2/cancel"
    const val LIMIT = 80 * 1024
    const val TTL = 540_000L
    private val fields = setOf("t2m", "td2m", "wind10m", "gust", "cape", "refc", "precip", "mslp",
        "rh2m", "vis", "tcdc", "pwat", "t850", "z500", "snod")

    fun envelope(token: String, service: String, at: Long) = JSONObject()
        .put("version", 2).put("token", token).put("service", service).put("at", at)

    fun decode(bytes: ByteArray, now: Long, limit: Int = LIMIT): JSONObject? = runCatching {
        require(bytes.size in 1..limit)
        val o = JSONObject(String(bytes, Charsets.UTF_8))
        require(o.getInt("version") == 2 && o.getString("service") in weather + setOf("point", "environment", "metar"))
        require(o.getString("token").matches(Regex("[a-f0-9-]{36}")))
        require(o.getLong("at") in (now - TTL)..(now + 60_000))
        o
    }.getOrNull()

    // Reject unknown products/models before Rust's legacy default-to-HRRR parsing.
    fun valid(q: JSONObject, service: String = "point"): Boolean = runCatching {
        require(q.getString("id").matches(Regex("w[0-9a-f]{1,8}")))
        require(q.getDouble("lat") in -90.0..90.0 && q.getDouble("lon") in -180.0..180.0)
        if (service == "metar") return@runCatching true
        if(service==DAILY) return@runCatching DailyPoint.of(q.getDouble("lat"),q.getDouble("lon")).matches(q)
        if (service in weather) return@runCatching validWeather(q, service)
        require(q.getInt("hours") in listOf(24, 48, 120))
        val models = q.getJSONArray("models")
        val products = q.getJSONArray("products")
        val ids = (0 until models.length()).map { models.getString(it) }
        require(ids.size in 1..3 && ids.distinct().size == ids.size)
        require(ids.all { it in listOf("hrrr", "gfs", "rap", "nam-nest") })
        require(ids.size == 1 || products.length() == 1)
        val names = (0 until products.length()).map { products.getString(it) }
        names.size in 1..8 && names.distinct().size == names.size && names.all { it in fields }
    }.getOrDefault(false)

    private fun validWeather(q: JSONObject, service: String): Boolean {
        val src = q.getString("source")
        val field = q.getString("field")
        val lead = q.getInt("lead")
        val run = q.getLong("run")
        require(run in 0L..4102444800L)
        if (service == "wpc") return src == "wpc" && field == "ero" && q.getInt("day") in 1..5 && run == 0L && lead == 0
        if (service == "spc") return src == "spc" && q.getInt("day") in 1..3 &&
            (field == "cat" || (q.getInt("day") == 1 && field in setOf("torn", "wind", "hail", "watch", "md")))
        if (service == "sounding") return src in setOf("hrrr", "rap", "nam-nest") && lead in 0..18 && run == 0L
        if (service == "map-frame") require(q.getInt("size") in setOf(192,256,384) && q.getDouble("span") in 0.00001..0.2)
        return when (src) {
            "storm" -> field in storm && service in setOf("map-frame", "map-probe") &&
                lead in -180..0 && lead % 2 == 0 && (run > 0L || lead == 0)
            "goes" -> field == "ir" && service in setOf("map-frame", "map-probe") &&
                lead in -180..0 && lead % 5 == 0 && (run != 0L || lead == 0)
            "mrms" -> when (field) {
                in rain -> service in setOf("map-frame", "map-probe") && (run != 0L || lead == 0) &&
                    if (field in accumulation) lead in -1440..0 && lead % 60 == 0
                    else lead in -180..0 && lead % 2 == 0
                else -> lead in -180..0 && field in setOf("refc", "low", "lowest")
            }
            "l2" -> q.getString("site").matches(Regex("[A-Z0-9]{4}")) && lead in 0..100 &&
                field in setOf("REF","VEL","SW","ZDR","PHI","KDP","CC","srv","section","vil","etop") &&
                (field != "srv" || (q.getDouble("east") in -80.0..80.0 && q.getDouble("north") in -80.0..80.0))
            "hrrr15" -> field == "refc" && lead in 0..1080 && lead % 15 == 0 && (run == 0L || lead > 0)
            "hrrr", "rap", "nam-nest" -> lead in 0..3600 && lead % 60 == 0 &&
                (field in setOf("refc","temp","dew","cape","pressure","srh") ||
                    (src == "hrrr" && field in setOf("wind","gust","snow")))
            else -> false
        }
    }
}
