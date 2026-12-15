package io.hookecho.HookEcho.wear

import kotlin.math.*
import org.json.JSONObject

/** Eastward and northward components in m/s. Storm motion points toward the reported bearing. */
internal data class StormVector(val u: Double, val v: Double) {
    val speed
        get() = hypot(u, v)

    val bearing
        get() = (Math.toDegrees(atan2(u, v)) + 360).roundToInt() % 360

    val label
        get() = if (speed < 0.05) "Stationary" else "To $bearing° · ${decimal(speed*1.943844)} kt"

    companion object {
        fun towards(degrees: Int, knots: Int): StormVector {
            val angle = Math.toRadians(degrees.toDouble())
            return StormVector(sin(angle) * knots / 1.943844, cos(angle) * knots / 1.943844)
        }
    }
}

internal data class Movers(val mean: StormVector, val right: StormVector, val left: StormVector)

/** Lightweight projections of the already decoded wxdata sounding. Heights are metres AGL. */
internal class SoundingAnalysis(val levels: List<DoubleArray>) {
    companion object {
        fun read(body: JSONObject): SoundingAnalysis {
            val a = body.getJSONArray("levels")
            return SoundingAnalysis(
                List(a.length()) { i -> DoubleArray(6) { a.getJSONArray(i).optDouble(it) } }
            )
        }
    }

    private val ordered =
        levels.size >= 2 &&
            levels.all { it.size == 6 && it[1].isFinite() } &&
            levels.zipWithNext().all { (a, b) -> a[1] < b[1] }

    private fun at(z: Int, col: Int): Double? {
        if (!ordered || z < levels.first()[1]) return null
        val i = levels.indexOfFirst { it[1] >= z }
        if (i < 0) return null
        val b = levels[i]
        if (b[1] == z.toDouble()) return b[col].takeIf { it.isFinite() }
        val a = levels[i - 1]
        return (a[col] + (b[col] - a[col]) * (z - a[1]) / (b[1] - a[1])).takeIf { it.isFinite() }
    }

    fun wind(z: Int): StormVector? {
        return StormVector(at(z, 4) ?: return null, at(z, 5) ?: return null)
    }

    fun shear(bottom: Int, top: Int): Double? {
        if (top <= bottom) return null
        val a = wind(bottom) ?: return null
        val b = wind(top) ?: return null
        return hypot(b.u - a.u, b.v - a.v)
    }

    // Match wxdata::sounding::bunkers_rm, using its 13 samples and 7.5 m/s deviation.
    val movers: Movers? by lazy {
        val winds = (0..6000 step 500).map { wind(it) ?: return@lazy null }
        val mean = StormVector(winds.map { it.u }.average(), winds.map { it.v }.average())
        val du = winds.last().u - winds.first().u
        val dv = winds.last().v - winds.first().v
        val magnitude = hypot(du, dv)
        if (magnitude < 1e-6) return@lazy null
        val k = 7.5 / magnitude
        Movers(
            mean,
            StormVector(mean.u + k * dv, mean.v - k * du),
            StormVector(mean.u - k * dv, mean.v + k * du),
        )
    }

    fun helicity(depth: Int, motion: StormVector): Double? {
        if (depth <= 0 || depth % 250 != 0 || !ordered || depth > levels.last()[1]) return null
        var a = wind(0) ?: return null
        var total = 0.0
        for (z in 250..depth step 250) {
            val b = wind(z) ?: return null
            total += (b.u - motion.u) * (a.v - motion.v) - (a.u - motion.u) * (b.v - motion.v)
            a = b
        }
        return total
    }

    fun crossings(temp: Double): List<Double> {
        if (!ordered) return emptyList()
        return levels.zipWithNext().mapNotNull { (a, b) ->
            if (a[2].isFinite() && b[2].isFinite() && a[2] > temp && b[2] <= temp)
                a[1] + (b[1] - a[1]) * (a[2] - temp) / (a[2] - b[2])
            else null
        }
    }

    fun isotherm(temp: Double): Double? {
        if (!ordered || levels.any { !it[2].isFinite() }) return null
        return crossings(temp).lastOrNull() ?: if (levels.all { it[2] <= temp }) 0.0 else null
    }

    fun lapse(bottom: Int, top: Int): Double? {
        if (top <= bottom) return null
        return ((at(bottom, 2) ?: return null) - (at(top, 2) ?: return null)) * 1000 /
            (top - bottom)
    }

    fun midLapse(): Double? {
        if (!ordered) return null
        val a = levels.firstOrNull { abs(it[0] - 700) < 0.5 } ?: return null
        val b = levels.firstOrNull { abs(it[0] - 500) < 0.5 } ?: return null
        if (b[1] <= a[1]) return null
        return ((a[2] - b[2]) * 1000 / (b[1] - a[1])).takeIf { it.isFinite() }
    }
}

// Fixed-layer definitions from wxdata::severe. Re-evaluate only for the local motion scenario.
internal fun scenarioIndices(
    profile: SoundingAnalysis,
    motion: StormVector,
    indices: JSONObject,
): Map<String, Double?> {
    val h1 = profile.helicity(1000, motion)
    val h3 = profile.helicity(3000, motion)
    val shear = profile.shear(0, 6000)
    val cape = indices.optDouble("sb").takeIf { it.isFinite() && it >= 0 }
    val lcl = indices.optDouble("lcl").takeIf { it.isFinite() && it >= 0 }
    val stp =
        if (cape != null && h1 != null && shear != null && lcl != null)
            (cape / 1500) *
                (max(0.0, h1) / 150) *
                (if (shear < 12.5) 0.0 else min(1.5, shear / 20)) *
                ((2000 - lcl) / 1000).coerceIn(0.0, 1.0)
        else null
    val scp =
        if (cape != null && h3 != null && shear != null)
            (cape / 1000) * (max(0.0, h3) / 50) * (if (shear < 10) 0.0 else min(1.0, shear / 20))
        else null
    return linkedMapOf(
        "SRH 0–1 km" to h1,
        "SRH 0–3 km" to h3,
        "EHI 0–1 km" to if (cape != null && h1 != null) cape * h1 / 160000 else null,
        "Fixed STP" to stp,
        "Fixed SCP" to scp,
    )
}
