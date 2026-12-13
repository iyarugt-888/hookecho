package io.hookecho.HookEcho.wear

/**
 * The Level 3 products the watch and the car show. [index] is the product number
 * `crates/hookecho-lite` takes over JNI (`nativeSetProduct`); [code] is the lowest tilt's product
 * in the bucket's keys, and [code] with another digit is a higher tilt ([codeAt]). [tilts] is how
 * many tilts the bucket carries for it (checked against KTLX's listing, 2026-12-10: N0–N3 for
 * reflectivity, correlation and precipitation type, N0–N1 for velocity).
 */
enum class Product(val index: Int, val code: String, val short: String, val label: String, val tilts: Int) {
    Reflectivity(0, "N0B", "REF", "Reflectivity", 4),
    Velocity(1, "N0G", "VEL", "Velocity", 2),
    Correlation(2, "N0C", "CC", "Correlation coefficient", 4),
    /** Hydrometeor classification (HC, product 165): rain, snow, hail and the rest, by class. */
    Hydrometeor(3, "N0H", "HC", "Precipitation type", 4),
    /** Enhanced echo tops (EET, 135): how high the storms reach, kft. One per volume. */
    EchoTops(4, "EET", "TOPS", "Storm tops", 1),
    /** Digital VIL (DVL, 134): water held aloft, kg/m² (high values: hail-bearing cores). */
    Vil(5, "DVL", "VIL", "Water aloft (VIL)", 1),
    /** Digital one-hour accumulation (DAA, 170), inches. */
    RainHour(6, "DAA", "1H", "Rain, last hour", 1),
    /** Digital storm-total accumulation (DTA, 172), inches. */
    RainTotal(7, "DTA", "TOT", "Rain, storm total", 1),
    ;

    /** Whether this is one tilt of a scan (it has tilts and an elevation angle). */
    val tilted: Boolean get() = tilts > 1

    /** A strength the tile and "strongest near you" can show (not correlation or classes). */
    val hasStrength: Boolean get() = this != Correlation && this != Hydrometeor

    /** The value's unit as shown after a number. */
    val unit: String get() = when (this) {
        Reflectivity -> "dBZ"
        Velocity -> "m/s"
        Correlation -> ""
        Hydrometeor -> ""
        EchoTops -> "kft"
        Vil -> "kg/m²"
        RainHour, RainTotal -> "in"
    }

    /** The product after this one, for a chip or a car button that steps through them. */
    fun next(): Product = values()[(ordinal + 1) % values().size]

    /** The bucket code at [tilt] (0 is the lowest), clamped to the tilts this product has. */
    fun codeAt(tilt: Int): String = if (!tilted) code else "N${tilt.coerceIn(0, tilts - 1)}${code.last()}"

    companion object {
        /**
         * A saved product by [name], or the old on/off velocity switch when none was saved
         * (settings from before the product choice had only that).
         */
        fun saved(name: String?, legacyVelocity: Boolean): Product =
            name?.let { n -> values().firstOrNull { it.name == n } }
                ?: if (legacyVelocity) Velocity else Reflectivity
    }
}

/** "Lowest tilt", "Tilt 2"…: how the watch names a tilt (its angle depends on the scan pattern). */
fun tiltLabel(tilt: Int): String = if (tilt <= 0) "Lowest tilt" else "Tilt ${tilt + 1}"

/**
 * The hydrometeor classes of the HC product, by the class code a gate reads: short name and what
 * it means. Matches `crates/hookecho-lite/src/palette.rs` `HC_CLASSES`.
 */
object Hydrometeor {
    val CLASSES: List<Triple<Int, String, String>> = listOf(
        Triple(10, "BI", "Biological"),
        Triple(20, "GC", "Ground clutter"),
        Triple(30, "IC", "Ice crystals"),
        Triple(40, "DS", "Dry snow"),
        Triple(50, "WS", "Wet snow"),
        Triple(60, "RA", "Rain"),
        Triple(70, "HR", "Heavy rain"),
        Triple(80, "BD", "Big drops"),
        Triple(90, "GR", "Graupel"),
        Triple(100, "HA", "Hail and rain"),
        Triple(110, "LH", "Large hail"),
        Triple(120, "GH", "Giant hail"),
        Triple(140, "UK", "Unknown"),
    )

    /** "Rain", "Large hail"…, or null for a code that is not a class. */
    fun name(code: Int): String? = CLASSES.firstOrNull { it.first == code }?.third

    /** Classes that say nothing about weather: not counted as "the strongest near you". */
    fun isWeather(code: Int): Boolean = code in 30..120
}
