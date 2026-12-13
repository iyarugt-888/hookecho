package io.hookecho.HookEcho.wear

import android.graphics.Bitmap

/**
 * The Rust radar raster (`crates/hookecho-lite`, loaded as `libhookecho_lite.so`): Level 3
 * decode, Mercator pixel → bin lookup and the `.pal` colour tables the app and the lite page use.
 * Not thread-safe: one owner, one thread at a time (callers hold it under a lock).
 */
class LiteRaster : AutoCloseable {
    private var handle: Long = nativeNew()

    var width = 0
        private set
    var height = 0
        private set

    fun setProduct(product: Product) = nativeSetProduct(handle, product.index)

    /** Output [w] × [h] pixels of [view], for the radar at [site]. */
    fun setView(site: Site, view: View, w: Int, h: Int) {
        width = w
        height = h
        nativeSetView(handle, site.lat, site.lon, view.lat, view.lon, w, h, view.zoom)
    }

    fun addFrame(bytes: ByteArray): Boolean = nativeAddFrame(handle, bytes)
    val frameCount: Int get() = nativeFrameCount(handle)
    fun clear() = nativeClear(handle)
    fun trim(keep: Int) = nativeTrim(handle, keep)

    /** Frame [idx] as a bitmap, or null before a view is set or for a missing frame. */
    fun render(idx: Int): Bitmap? {
        if (width <= 0 || height <= 0) return null
        val px = IntArray(width * height)
        if (!nativeRender(handle, idx, px)) return null
        return Bitmap.createBitmap(px, width, height, Bitmap.Config.ARGB_8888)
    }

    /** Frame [idx]'s elevation angle, degrees; null for a volume product. */
    fun elevation(idx: Int): Float? = nativeElevation(handle, idx).takeUnless { it.isNaN() }

    /** The product's legend colours, ARGB (see `Raster::legend`): up to [n]. */
    fun legend(n: Int): IntArray {
        val out = IntArray(n)
        val got = nativeLegend(handle, out)
        return out.copyOf(got.coerceIn(0, n))
    }

    /** The raw reading at output pixel x, y (see [formatReading] for the encoding). */
    fun reading(idx: Int, x: Int, y: Int): Float = nativeReading(handle, idx, x, y)

    override fun close() {
        val h = handle
        handle = 0
        nativeFree(h)
    }

    companion object {
        init {
            System.loadLibrary("hookecho_lite")
        }

        /** An NST product's storm cells as text (see [StormCells.parse]), or null for junk. */
        fun storms(bytes: ByteArray): String? = nativeStorms(bytes)

        @JvmStatic private external fun nativeStorms(bytes: ByteArray): String?

        @JvmStatic private external fun nativeNew(): Long
        @JvmStatic private external fun nativeFree(h: Long)
        @JvmStatic private external fun nativeSetProduct(h: Long, product: Int)
        @JvmStatic private external fun nativeSetView(
            h: Long, radarLat: Double, radarLon: Double, lat: Double, lon: Double, w: Int, hgt: Int, zoom: Double,
        )
        @JvmStatic private external fun nativeAddFrame(h: Long, bytes: ByteArray): Boolean
        @JvmStatic private external fun nativeFrameCount(h: Long): Int
        @JvmStatic private external fun nativeClear(h: Long)
        @JvmStatic private external fun nativeTrim(h: Long, keep: Int)
        @JvmStatic private external fun nativeRender(h: Long, idx: Int, out: IntArray): Boolean
        @JvmStatic private external fun nativeReading(h: Long, idx: Int, x: Int, y: Int): Float
        @JvmStatic private external fun nativeLegend(h: Long, out: IntArray): Int
        @JvmStatic private external fun nativeElevation(h: Long, idx: Int): Float
    }
}
