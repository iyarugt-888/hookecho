package io.hookecho.HookEcho.wear

/** Display limits mirror the phone's MRMS ramps. Probes can exceed the colour range. */
internal data class StormLayer(
    val name: String,
    val description: String,
    val unit: String,
    val low: Double,
    val high: Double,
)

internal val stormLayers = mapOf(
    "lightning" to StormLayer("CG lightning", "NLDN · last 5 min", "CG", 0.0, 1.0),
    "mesh" to StormLayer("Hail size", "MESH · estimate", "mm", 10.0, 75.0),
    "hailswath" to StormLayer("Hail swath", "Peak MESH · 1 h", "mm", 19.0, 75.0),
    "posh" to StormLayer("Severe hail %", "POSH · estimate", "%", 10.0, 100.0),
    "shi" to StormLayer("Hail index", "Severe hail index", "", 10.0, 400.0),
    "mrms-vil" to StormLayer("VIL", "Liquid aloft", "kg/m²", 0.1, 80.0),
    "mrms-etop18" to StormLayer("18 dBZ tops", "Above sea level", "km MSL", 1.5, 21.0),
    "mrms-etop50" to StormLayer("50 dBZ tops", "Above sea level", "km MSL", 1.5, 21.0),
)

/** Search the downloaded square (including its off-screen margins) once per frame.
 * Equal intensities use the closest pixel, so a binary CG grid seeks nearby activity. */
internal fun WeatherKey.stormTarget(codes: ByteArray): View? {
    if (!storm || codes.size != size * size) return null
    var best = 1
    var distance = Double.POSITIVE_INFINITY
    var target = -1
    fun offset(i: Int) = i + .5 - size / 2.0
    for (i in codes.indices) {
        val code = codes[i].toInt() and 255
        if (code < 2 || code < best) continue
        val dx = offset(i % size)
        val dy = offset(i / size)
        val d = dx * dx + dy * dy
        if (code > best || d < distance) {
            best = code
            distance = d
            target = i
        }
    }
    if (target < 0) return null
    val scale = span * MapMath.world(view.zoom) / size
    return MapMath.pan(view, -offset(target % size) * scale, -offset(target / size) * scale)
}
