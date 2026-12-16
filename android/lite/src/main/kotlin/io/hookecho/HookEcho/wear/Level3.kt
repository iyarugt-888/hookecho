package io.hookecho.HookEcho.wear

import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.time.Instant
import java.time.ZoneOffset
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter

/**
 * The NEXRAD Level 3 super-res products the watch shows, straight from the public Unidata
 * bucket the lite page reads (no account, no HookEcho server in between). Reflectivity is N0B,
 * velocity N0G, correlation coefficient N0C, all 0.5° tilt (see [Product]); a scan is a few hundred kB, which is what a watch on LTE can
 * afford to loop.
 */
object Level3 {
    const val BUCKET = "https://unidata-nexrad-level3.s3.amazonaws.com"
    private const val USER_AGENT = "hookecho-wear (github.com/d4vid87/hookecho)"
    private const val MAX_BYTES = 4 * 1024 * 1024

    /**
     * The bucket's site code: every four-letter site drops its first letter (KTLX → TLX, PHMO →
     * HMO, TJUA → JUA — checked against the bucket's listings); three-letter codes verbatim.
     */
    fun bucketSite(id: String) = if (id.length == 4) id.substring(1) else id

    private val day = DateTimeFormatter.ofPattern("yyyy_MM_dd").withZone(ZoneOffset.UTC)
    private val hour = DateTimeFormatter.ofPattern("yyyy_MM_dd_HH").withZone(ZoneOffset.UTC)
    private val keyTime = Regex("""_(\d{4})_(\d\d)_(\d\d)_(\d\d)_(\d\d)_(\d\d)$""")

    /** When a key (`TLX_N0B_2026_08_27_18_30_40`, UTC) was scanned, or null for anything else. */
    fun timeOf(key: String): Instant? {
        val m = keyTime.find(key) ?: return null
        val (y, mo, d, hh, mm, ss) = m.destructured
        return runCatching {
            ZonedDateTime.of(y.toInt(), mo.toInt(), d.toInt(), hh.toInt(), mm.toInt(), ss.toInt(), 0, ZoneOffset.UTC)
                .toInstant()
        }.getOrNull()
    }

    /**
     * The listing URLs for the last [hours] of a site's product, newest day first: today's
     * prefix starting [hours] back, then yesterday's for a site just past midnight UTC.
     */
    fun listUrls(site: String, product: Product, now: Instant, hours: Long = 2): List<String> =
        listUrls(site, product.code, now, hours)

    /** As above for any product code in the bucket ("NST" for storm tracks). */
    fun listUrls(site: String, code: String, now: Instant, hours: Long = 2): List<String> {
        val s = bucketSite(site)
        val p = code
        val after = now.minusSeconds(hours * 3600)
        return listOf(now, now.minusSeconds(86400)).map { d ->
            val start = if (day.format(d) == day.format(after)) "${s}_${p}_${hour.format(after)}" else ""
            "$BUCKET/?list-type=2&prefix=${s}_${p}_${day.format(d)}" +
                (if (start.isNotEmpty()) "&start-after=$start" else "")
        }
    }

    /** Keys from one S3 ListObjectsV2 page. */
    fun parseKeys(xml: String): List<String> =
        Regex("<Key>([^<]+)</Key>").findAll(xml).map { it.groupValues[1] }.toList()

    /** The newest [frames] keys for a site and product, oldest first; empty when offline. */
    fun latestKeys(site: String, product: Product, frames: Int, now: Instant = Instant.now()): List<String> =
        latestKeys(site, product.code, frames, now)

    fun latestKeys(site: String, code: String, frames: Int, now: Instant = Instant.now()): List<String> {
        val keys = sortedSetOf<String>()
        for (url in listUrls(site, code, now)) {
            val xml = runCatching { String(get(url), Charsets.UTF_8) }.getOrNull() ?: continue
            // Nothing after [now]: in archive mode [now] is the chosen time, and the day's listing
            // runs on past it.
            keys += parseKeys(xml).filter { k -> timeOf(k)?.let { it <= now } == true }
            if (keys.size >= frames) break
        }
        return keys.sortedBy { timeOf(it) }.takeLast(frames)
    }

    fun fetch(key: String): ByteArray? = runCatching { get("$BUCKET/$key") }.getOrNull()

    /**
     * GET with timeouts and a size cap, so a bad link cannot pin a watch or a car screen.
     * [userAgent] and [accept] let the car name itself to api.weather.gov, which asks for both.
     */
    fun get(url: String, userAgent: String = USER_AGENT, accept: String? = null, maxBytes: Int = MAX_BYTES,
            connectMs: Int = 10_000, readMs: Int = 15_000): ByteArray {
        val c = URL(url).openConnection() as HttpURLConnection
        c.connectTimeout = connectMs
        c.readTimeout = readMs
        c.setRequestProperty("User-Agent", userAgent)
        if (accept != null) c.setRequestProperty("Accept", accept)
        try {
            if (c.responseCode != 200) error("HTTP ${c.responseCode}")
            c.inputStream.use { input ->
                val out = ByteArrayOutputStream()
                val buf = ByteArray(16 * 1024)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    if (out.size() > minOf(MAX_BYTES, maxBytes)) error("too large")
                }
                return out.toByteArray()
            }
        } finally {
            c.disconnect()
        }
    }
}
