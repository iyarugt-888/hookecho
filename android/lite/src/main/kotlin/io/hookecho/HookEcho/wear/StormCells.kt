package io.hookecho.HookEcho.wear

import java.time.Instant

/** A forecast position of a storm cell, [minutes] ahead of the scan. */
data class TrackPoint(val minutes: Int, val lat: Double, val lon: Double)

/**
 * One SCIT storm cell from the radar's NST product: where it is, the bearing it moves toward and
 * its speed (both null for a cell just found), and its 15–60 minute forecast track.
 */
data class StormCell(
    val id: String,
    val lat: Double,
    val lon: Double,
    val towardDeg: Float?,
    val speedKt: Float?,
    val track: List<TrackPoint>,
)

/**
 * A rotation detection from the radar's NMD product: [kind] is "TVS", "ETVS", "Mesocyclone",
 * "MDA" and so on, as the product names it.
 */
data class Rotation(val kind: String, val lat: Double, val lon: Double) {
    /** A tornado vortex signature (TVS or ETVS), the strongest rotation the radar reports. */
    val tornadic: Boolean get() = kind.contains("TVS")

    /** What a tap says: "Tornado vortex signature (TVS)", "Mesocyclone (MDA)". */
    val label: String get() = if (tornadic) "Tornado vortex signature ($kind)" else "Mesocyclone ($kind)"
}

/**
 * The radar's tracked storm cells, decoded by the Rust core (`crates/hookecho-lite/src/storms.rs`,
 * the same table parser as the desktop) from the small NST product in the public bucket, with the
 * rotation detections of its NMD product.
 */
data class StormCells(
    val time: Instant?,
    val cells: List<StormCell>,
    /** Rotation detections (NMD), fetched beside the cells. */
    val rotations: List<Rotation> = emptyList(),
) {
    /**
     * The cell whose forecast track passes nearest [lat]/[lon] within [km] (its current position
     * counts too), with when it gets there (minutes) and how close (km); null when none does.
     */
    fun heading(lat: Double, lon: Double, km: Double = 10.0): Approach? {
        var best: Approach? = null
        for (c in cells) {
            if (c.towardDeg == null) continue
            val points = listOf(TrackPoint(0, c.lat, c.lon)) + c.track
            for (p in points) {
                val d = MapMath.km(lat, lon, p.lat, p.lon)
                if (d <= km && (best == null || p.minutes < best.minutes || (p.minutes == best.minutes && d < best.km))) {
                    best = Approach(c, p.minutes, d)
                }
            }
        }
        return best
    }

    data class Approach(val cell: StormCell, val minutes: Int, val km: Double)

    companion object {
        /** Parse the Rust core's text: a `T <unix|->` line, then `id lat lon toward kt track` rows. */
        fun parse(text: String): StormCells {
            var time: Instant? = null
            val cells = ArrayList<StormCell>()
            val rotations = ArrayList<Rotation>()
            for (line in text.lines()) {
                if (line.startsWith("R\t")) {
                    val f = line.split('\t')
                    if (f.size < 4) continue
                    rotations += Rotation(f[1], f[2].toDoubleOrNull() ?: continue, f[3].toDoubleOrNull() ?: continue)
                    continue
                }
                if (line.startsWith("T ")) {
                    time = line.substring(2).trim().toLongOrNull()?.let(Instant::ofEpochSecond)
                    continue
                }
                val f = line.split('\t')
                if (f.size < 6) continue
                val lat = f[1].toDoubleOrNull() ?: continue
                val lon = f[2].toDoubleOrNull() ?: continue
                val track = f[5].split(';').mapNotNull { item ->
                    val p = item.split(':')
                    if (p.size != 3) return@mapNotNull null
                    TrackPoint(p[0].toIntOrNull() ?: return@mapNotNull null, p[1].toDoubleOrNull() ?: return@mapNotNull null, p[2].toDoubleOrNull() ?: return@mapNotNull null)
                }
                cells += StormCell(f[0], lat, lon, f[3].toFloatOrNull(), f[4].toFloatOrNull(), track)
            }
            return StormCells(time, cells, rotations)
        }

        /**
         * The newest NST product for [site] with the rotation detections of its newest NMD, or
         * null when offline or there is no NST. A missing NMD just means no rotations. Blocking.
         */
        fun fetch(site: String, at: Instant? = null): StormCells? {
            val cells = latest(site, "NST", at) ?: return null
            val nmd = latest(site, "NMD", at)
            return cells.copy(rotations = nmd?.rotations.orEmpty())
        }

        /** The newest product at or before [at] (now when null). */
        private fun latest(site: String, code: String, at: Instant?): StormCells? {
            val key = Level3.latestKeys(site, code, 1, at ?: Instant.now()).lastOrNull() ?: return null
            val bytes = Level3.fetch(key) ?: return null
            return runCatching { LiteRaster.storms(bytes) }.getOrNull()?.let(::parse)
        }
    }
}

/** "NE", "SW": the compass point of a bearing, as [compass] names them. */
fun compassName(deg: Float): String =
    listOf("N", "NE", "E", "SE", "S", "SW", "W", "NW")[(((deg % 360 + 360) % 360 + 22.5) / 45.0).toInt() % 8]
