package io.hookecho.HookEcho.wear

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors

/**
 * USGS National Map tiles (public domain, keyless, the same service the lite page uses) with a
 * small in-memory cache: a watch face needs four to nine tiles, and a session of panning a few
 * dozen. Fetches run on a two-thread pool so a slow link never blocks the map; [onLoaded] asks the
 * screen to redraw when one lands.
 */
class BasemapTiles(private val onLoaded: () -> Unit) {
    private val cache = object : LruCache<String, Bitmap>(12 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.byteCount
    }
    private val pending = ConcurrentHashMap.newKeySet<String>()
    private val pool = Executors.newFixedThreadPool(2)

    /** A tile, from the cache or (fetched in the background) null for now. */
    fun get(style: Basemap, z: Int, x: Int, y: Int): Bitmap? {
        val url = url(style, z, x, y) ?: return null
        cache.get(url)?.let { return it }
        if (pending.add(url)) {
            pool.execute {
                val bmp = runCatching { Level3.get(url) }.getOrNull()
                    ?.let { BitmapFactory.decodeByteArray(it, 0, it.size) }
                if (bmp != null) {
                    cache.put(url, bmp)
                    onLoaded()
                }
                pending.remove(url)
            }
        }
        return null
    }

    /** A tile only if it is already held; never fetches (the stand-in while a new zoom loads). */
    fun cached(style: Basemap, z: Int, x: Int, y: Int): Bitmap? = url(style, z, x, y)?.let { cache.get(it) }

    private fun url(style: Basemap, z: Int, x: Int, y: Int): String? {
        val service = when (style) {
            Basemap.Topo -> "USGSTopo"
            Basemap.Relief -> "USGSShadedReliefOnly"
            Basemap.None -> return null
        }
        // ArcGIS tile URLs are z/y/x, not z/x/y.
        return "https://basemap.nationalmap.gov/arcgis/rest/services/$service/MapServer/tile/$z/$y/$x"
    }

    fun close() = pool.shutdownNow()
}

/** Basemaps the watch (and the car) can draw under the radar. */
enum class Basemap(val label: String) {
    /** USGS topo, dimmed for an OLED face at night. */
    Topo("Topo (dimmed)"),
    /** USGS shaded relief only: lighter on the eye and on the link. */
    Relief("Shaded relief"),
    /** No basemap: radar on black, the cheapest on battery and data. */
    None("None"),
}
