package io.hookecho.HookEcho.wear

import android.content.Context

/** Where "me" comes from: the watch's own fix, a point set by hand, or nowhere. */
enum class LocationMode(val label: String) {
    Auto("Automatic"),
    Manual("Set by hand"),
    Off("Off"),
}

/** The site setting that follows the radar HookEcho on the phone shows (see [Relay]). */
const val PHONE_SITE = "@phone"

/**
 * The site id to show for a [setting]: itself, or for [PHONE_SITE] the phone's site (null when
 * the phone has said nothing lately, which falls back to the nearest).
 */
fun wantedSite(setting: String, phoneSite: String?): String? =
    if (setting == PHONE_SITE) phoneSite else setting

/** Velocity units shown in a gate reading. */
enum class SpeedUnit(val label: String) { Knots("kt"), MetresPerSecond("m/s"), MilesPerHour("mph") }

/**
 * The watch's radar settings, kept in plain SharedPreferences: there is no account and nothing
 * leaves the watch but the data requests themselves. One of those carries the place: the NWS alerts query.
 */
data class WatchSettings(
    /** A NEXRAD id, or "" to follow the nearest site to the watch's own position. */
    val site: String = "",
    val product: Product = Product.Reflectivity,
    /** Which tilt of [product]: 0 the lowest (clamped to the tilts it has, see [Product.codeAt]). */
    val tilt: Int = 0,
    val loop: Boolean = true,
    val frames: Int = 6,
    /** Milliseconds a loop frame stays up (the last one is held three times as long). */
    val frameMs: Int = 500,
    /** Radar opacity, 0.4–1. */
    val opacity: Float = 0.85f,
    val basemap: Basemap = Basemap.Topo,
    val speedUnit: SpeedUnit = SpeedUnit.Knots,
    /** Minutes between background refreshes of the tile and complication. */
    val refreshMin: Int = 15,
    /** Where "me" is for nearest site, "near me" and alerts here: see [home]. */
    val locationMode: LocationMode = LocationMode.Auto,
    /** The point set by hand, used when [locationMode] is Manual; NaN until one is set. */
    val homeLat: Double = Double.NaN,
    val homeLon: Double = Double.NaN,
    /** Draw NWS warning polygons on the map. */
    val warnings: Boolean = true,
    /** Draw the radar's tracked storm cells and their forecast tracks (NST). */
    val storms: Boolean = true,
    /** Draw range rings every 50 km around the radar. */
    val rings: Boolean = false,
    val surfaceReports: Boolean = true,
    /** Show the colour legend along the bottom of the map. */
    val legend: Boolean = true,
    /** Buzz with a notification when a new warning covers "me" (checked at each refresh). */
    val notifyWarnings: Boolean = true,
    /** Show the detections HookEcho on the phone relays (tornado ID, debris, couplets). */
    val relay: Boolean = true,
    /** Buzz for a relayed tornado or debris signature near "me": experimental, so only when asked for. */
    val notifyRelay: Boolean = false,
    /** Keep the watch map centred where the phone's map is (as the phone relays it). */
    val followPhone: Boolean = false,
    /** Archive mode: the map shows the scans up to this time (epoch s, UTC); 0 is live. */
    val archiveAt: Long = 0,
    val tileMetric: TileMetric = TileMetric.Rain,
    val tileHours: Int = 12,
    val tilePlots: Boolean = true,
    val radarPanel: Boolean = false,
    /** The forecast tile's graphs, product slugs in order (at most [ForecastTile.MAX]). */
    val tileProducts: List<String> = ForecastTile.DEFAULT,
    /** How often the phone reads the tile's forecast, hours; 0 off (the phone keeps the record). */
    val forecastEveryH: Int = 0,
    /** The last map view, restored on open. */
    val lat: Double = Double.NaN,
    val lon: Double = Double.NaN,
    val zoom: Double = 7.0,
    val dashboard: Boolean = false,
    val todayLaunch:Boolean=false,
    val fahrenheit:Boolean=true,
    val rainMm:Boolean=true,
    val rainThreshold:Int=30,
    val pinchDouble: PinchAction = PinchAction.Off,
    val pinchTriple: PinchAction = PinchAction.Off,
    val pinchSensitivity: Int = 1,
    /** The crown as calibrated: see [CrownTuning]. */
    val crown: CrownTuning = CrownTuning(),
    val wheel: String? = null,
    val previousProduct: Product = Product.Velocity,
    /** How the app looks ([Look]): its accent, closer rows, and no animation. */
    val accent: Accent = Accent.Sky,
    val compact: Boolean = false,
    val still: Boolean = false,
    /** The dashboard's cards, in order. The tools under them always show. */
    val cards: List<Card> = DashCard.entries,
) {
    /** Whether a position (by hand or the watch's own) may stand for "me". */
    val useLocation: Boolean get() = locationMode != LocationMode.Off

    /** The tilt actually shown: [tilt] clamped to what [product] has. */
    val shownTilt: Int get() = tilt.coerceIn(0, product.tilts - 1)

    /** The bucket code shown: "N0B", "N2C"… */
    val code: String get() = product.codeAt(tilt)

    /**
     * Where "me" is: the watch's [fix] when Automatic, the point set by hand when Manual (or
     * none, before one is set), and nowhere when Off.
     */
    fun home(fix: DoubleArray?): DoubleArray? = when (locationMode) {
        LocationMode.Auto -> fix
        LocationMode.Manual -> if (homeLat.isNaN() || homeLon.isNaN()) null else doubleArrayOf(homeLat, homeLon)
        LocationMode.Off -> null
    }

    companion object {
        val FRAME_CHOICES = listOf(4, 6, 10)
        val SPEED_CHOICES = listOf(300, 500, 800)
        val OPACITY_CHOICES = listOf(0.6f, 0.85f, 1.0f)
        val REFRESH_CHOICES = listOf(15, 30, 60)

        private const val PREFS = "watch_settings"
        /**
         * The buzz as chosen on a version where it starts off. "notifyRelay" used to start on and was
         * written with every other setting, so true there does not say that anyone asked for it.
         */
        private const val RELAY_CHOSEN = "notifyRelayChosen"

        fun load(context: Context): WatchSettings {
            val p = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val d = WatchSettings()
            return WatchSettings(
                todayLaunch=p.getBoolean("todayLaunch",false),
                fahrenheit=p.getBoolean("dailyF",true),
                rainMm=p.getBoolean("rainMm",true),
                rainThreshold=p.getInt("rainThreshold",30),
                dashboard = p.getBoolean("dashboard", false),
                accent = Accent.entries.firstOrNull { it.name == p.getString("accent", null) } ?: d.accent,
                compact = p.getBoolean("compact", d.compact),
                still = p.getBoolean("still", d.still),
                cards = p.getString("cards", null)?.let(DashCard::parse) ?: d.cards,
                crown = CrownTuning(
                    p.getInt("crownSensitivity", 1).coerceIn(0, 2),
                    p.getInt("crownReversal", 1).coerceIn(0, 2),
                    CrownHaptics.saved(p.getString("crownHaptics", null)),
                    p.getBoolean("crownRim", false),
                    p.getBoolean("crownGesture", CrownTuning.before(p.getInt("crownSensitivity", 1), p.getInt("crownReversal", 1))),
                ),
                wheel = p.getString("wheel", null),
                previousProduct = Product.saved(p.getString("previousProduct", null), true),
                pinchSensitivity = p.getInt("pinchSensitivity", 1).coerceIn(0, 2),
                pinchDouble = PinchAction.saved(p.getString("pinchDouble", null), if (p.getBoolean("pinchBack", false)) PinchAction.Back else PinchAction.Off),
                pinchTriple = PinchAction.saved(p.getString("pinchTriple", null), PinchAction.Off),
                site = p.getString("site", d.site) ?: d.site,
                // Before the product choice there was one switch: on meant velocity.
                product = Product.saved(p.getString("product", null), p.getBoolean("velocity", false)),
                tilt = p.getInt("tilt", d.tilt).coerceIn(0, 3),
                loop = p.getBoolean("loop", d.loop),
                frames = p.getInt("frames", d.frames).coerceIn(1, 10),
                frameMs = p.getInt("frameMs", d.frameMs).coerceIn(100, 2000),
                opacity = p.getFloat("opacity", d.opacity).coerceIn(0.4f, 1f),
                basemap = runCatching { Basemap.valueOf(p.getString("basemap", null)!!) }.getOrDefault(d.basemap),
                speedUnit = runCatching { SpeedUnit.valueOf(p.getString("speedUnit", null)!!) }
                    .getOrDefault(d.speedUnit),
                refreshMin = p.getInt("refreshMin", d.refreshMin).coerceIn(15, 240),
                // Before the three modes there was one switch: on meant automatic.
                locationMode = p.getString("locationMode", null)
                    ?.let { runCatching { LocationMode.valueOf(it) }.getOrNull() }
                    ?: if (p.getBoolean("useLocation", true)) LocationMode.Auto else LocationMode.Off,
                homeLat = p.getFloat("homeLat", Float.NaN).toDouble(),
                homeLon = p.getFloat("homeLon", Float.NaN).toDouble(),
                warnings = p.getBoolean("warnings", d.warnings),
                storms = p.getBoolean("storms", d.storms),
                surfaceReports = p.getBoolean("surfaceReports", d.surfaceReports),
                rings = p.getBoolean("rings", d.rings),
                legend = p.getBoolean("legend", d.legend),
                notifyWarnings = p.getBoolean("notifyWarnings", d.notifyWarnings),
                relay = p.getBoolean("relay", d.relay),
                // Both, so that switching it off on an older version is still off here.
                notifyRelay = p.getBoolean(RELAY_CHOSEN, false) && p.getBoolean("notifyRelay", false),
                followPhone = p.getBoolean("followPhone", d.followPhone),
                archiveAt = p.getLong("archiveAt", d.archiveAt),
                tileMetric = TileMetric.entries.firstOrNull { it.name == p.getString("tileMetric", null) } ?: d.tileMetric,
                tileHours = p.getInt("tileHours", 12).takeIf { it in listOf(6, 12, 24) } ?: 12,
                tilePlots = p.getBoolean("tilePlots", true),
                radarPanel = p.getBoolean("radarPanel", false),
                tileProducts = p.getString("tileProducts", null)?.split(",")?.filter { it in ForecastTile.SLUGS }?.distinct()?.take(ForecastTile.MAX)?.takeIf { it.isNotEmpty() }
                    ?: d.tileProducts,
                forecastEveryH = p.getInt("forecastEveryH", d.forecastEveryH),
                lat = p.getFloat("lat", Float.NaN).toDouble(),
                lon = p.getFloat("lon", Float.NaN).toDouble(),
                zoom = p.getFloat("zoom", d.zoom.toFloat()).toDouble()
                    .coerceIn(MapMath.MIN_ZOOM, WATCH_MAX_ZOOM),
            )
        }

        fun save(context: Context, s: WatchSettings) {
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
                .putString("site", s.site)
                .putBoolean("todayLaunch",s.todayLaunch).putBoolean("dailyF",s.fahrenheit)
                .putBoolean("rainMm",s.rainMm).putInt("rainThreshold",s.rainThreshold)
                .putBoolean("dashboard", s.dashboard)
                .putString("accent", s.accent.name)
                .putBoolean("compact", s.compact)
                .putBoolean("still", s.still)
                .putString("cards", s.cards.joinToString(",") { it.name })
                .putInt("pinchSensitivity", s.pinchSensitivity)
                .putString("pinchDouble", s.pinchDouble.name)
                .putString("pinchTriple", s.pinchTriple.name)
                .putInt("crownSensitivity", s.crown.sensitivity)
                .putInt("crownReversal", s.crown.reversal)
                .putString("crownHaptics", s.crown.haptics.name)
                .putBoolean("crownRim", s.crown.rim)
                .putBoolean("crownGesture", s.crown.gesture)
                .putString("wheel", s.wheel)
                .putString("previousProduct", s.previousProduct.name)
                .putString("product", s.product.name)
                .putInt("tilt", s.tilt)
                .putBoolean("loop", s.loop)
                .putInt("frames", s.frames)
                .putInt("frameMs", s.frameMs)
                .putFloat("opacity", s.opacity)
                .putString("basemap", s.basemap.name)
                .putString("speedUnit", s.speedUnit.name)
                .putInt("refreshMin", s.refreshMin)
                .putString("locationMode", s.locationMode.name)
                .putFloat("homeLat", s.homeLat.toFloat())
                .putFloat("homeLon", s.homeLon.toFloat())
                .putBoolean("warnings", s.warnings)
                .putBoolean("storms", s.storms)
                .putBoolean("surfaceReports", s.surfaceReports)
                .putBoolean("rings", s.rings)
                .putBoolean("legend", s.legend)
                .putBoolean("notifyWarnings", s.notifyWarnings)
                .putBoolean("relay", s.relay)
                .putBoolean("notifyRelay", s.notifyRelay).putBoolean(RELAY_CHOSEN, s.notifyRelay)
                .putBoolean("followPhone", s.followPhone)
                .putLong("archiveAt", s.archiveAt)
                .putString("tileMetric", s.tileMetric.name)
                .putInt("tileHours", s.tileHours)
                .putBoolean("tilePlots", s.tilePlots)
                .putBoolean("radarPanel", s.radarPanel)
                .putString("tileProducts", s.tileProducts.joinToString(","))
                .putInt("forecastEveryH", s.forecastEveryH)
                .putFloat("lat", s.lat.toFloat())
                .putFloat("lon", s.lon.toFloat())
                .putFloat("zoom", s.zoom.toFloat())
                .apply()
        }
    }
}

/**
 * A gate reading as the watch shows it: `42.5 dBZ`, `-31 kt`, `CC 0.97` (negative is toward the radar),
 * or why there is no value. [raw] follows the JNI encoding in `hookecho-lite/src/android.rs`:
 * the value; −∞ below threshold; +∞ range-folded; NaN no data.
 */
fun formatReading(raw: Float, product: Product, unit: SpeedUnit): String = when {
    raw.isNaN() -> "No data"
    raw == Float.NEGATIVE_INFINITY -> "Below threshold"
    raw == Float.POSITIVE_INFINITY -> "Range folded"
    product == Product.Reflectivity -> "%.1f dBZ".format(raw)
    product == Product.Correlation -> "CC %.2f".format(raw)
    product == Product.Hydrometeor -> Hydrometeor.name(raw.toInt()) ?: "Unclassified"
    product == Product.EchoTops -> "Tops %.0f kft".format(raw)
    product == Product.Vil -> "VIL %.1f kg/m²".format(raw)
    product == Product.RainHour -> "%.2f in last hour".format(raw)
    product == Product.RainTotal -> "%.2f in storm total".format(raw)
    else -> {
        val v = when (unit) {
            SpeedUnit.Knots -> raw * 1.943844f
            SpeedUnit.MetresPerSecond -> raw
            SpeedUnit.MilesPerHour -> raw * 2.236936f
        }
        val dir = if (raw < 0) "inbound" else if (raw > 0) "outbound" else ""
        "%.0f %s %s".format(v, unit.label, dir).trim()
    }
}

/** A speed given in knots, in the watch's unit: "44 kt", "23 m/s", "51 mph". */
fun formatKnots(kt: Float, unit: SpeedUnit): String = when (unit) {
    SpeedUnit.Knots -> "%.0f kt".format(kt)
    SpeedUnit.MetresPerSecond -> "%.0f m/s".format(kt / 1.943844f)
    SpeedUnit.MilesPerHour -> "%.0f mph".format(kt * 1.150779f)
}

/**
 * What a tap on a storm cell says: "Storm G9 · moving NE 44 kt", then, when its forecast track
 * passes [here], "Near you in about 30 min" (or "At your location" when it already is).
 */
fun stormText(cell: StormCell, cells: StormCells, here: DoubleArray?, unit: SpeedUnit): String {
    val toward = cell.towardDeg
    val kt = cell.speedKt
    val motion = if (toward != null && kt != null) "moving ${compassName(toward)} ${formatKnots(kt, unit)}" else "new, no motion yet"
    val near = here?.let { cells.heading(it[0], it[1]) }?.takeIf { it.cell.id == cell.id }
    val tail = when {
        near == null -> ""
        near.minutes == 0 -> "\nAt your location"
        else -> "\nNear you in about ${near.minutes} min"
    }
    return "Storm ${cell.id} · $motion$tail"
}

/** The archive time the map shows, or null when live. */
val WatchSettings.archive: java.time.Instant? get() = archiveAt.takeIf { it > 0 }?.let(java.time.Instant::ofEpochSecond)
