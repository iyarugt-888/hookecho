package io.hookecho.HookEcho

import org.json.JSONObject

/** Small connected RPCs. The point payload itself keeps the Rust v1 schema. */
object PointLink {
    const val CAPABILITY = "hookecho_point_v2"
    const val REGIONAL = "hookecho_regional_v2"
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
        require(o.getInt("version") == 2 && o.getString("service") in listOf("point", "environment", "metar"))
        require(o.getString("token").matches(Regex("[a-f0-9-]{36}")))
        require(o.getLong("at") in (now - TTL)..(now + 60_000))
        o
    }.getOrNull()

    // Reject unknown products/models before Rust's legacy default-to-HRRR parsing.
    fun valid(q: JSONObject, service: String = "point"): Boolean = runCatching {
        require(q.getString("id").matches(Regex("w[0-9a-f]{1,8}")))
        require(q.getDouble("lat") in -90.0..90.0 && q.getDouble("lon") in -180.0..180.0)
        if (service == "metar") return@runCatching true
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
}
