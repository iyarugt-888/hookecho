package io.hookecho.HookEcho.wear

import org.json.JSONArray

/** A NEXRAD site the watch can show. */
data class Site(val id: String, val city: String, val state: String, val lat: Double, val lon: Double)

/**
 * The site list, from the one committed registry (`site/src/data/nexrad-sites.json`, copied into
 * the APK's assets at build time by `wear/build.gradle.kts`, not a second copy in the tree).
 * TDWR and non-NEXRAD networks are dropped: the bucket has no super-res digital products for them.
 */
object Sites {
    fun parse(json: String): List<Site> {
        val a = JSONArray(json)
        val out = ArrayList<Site>(a.length())
        for (i in 0 until a.length()) {
            val o = a.getJSONObject(i)
            if (o.optString("network") != "nexrad") continue
            val id = o.getString("id")
            if (id.length != 4) continue
            out += Site(id, o.optString("city"), o.optString("state"), o.getDouble("lat"), o.getDouble("lon"))
        }
        return out
    }

    /** Sites nearest a point, nearest first. */
    fun nearest(sites: List<Site>, lat: Double, lon: Double, n: Int = 20): List<Site> =
        sites.sortedBy { MapMath.km(lat, lon, it.lat, it.lon) }.take(n)
}
