package io.hookecho.HookEcho.wear

import java.time.Duration
import java.time.Instant

/** Automatic fixes expire independently of the observation they locate. */
internal data class WatchFix(
    val lat: Double, val lon: Double, val measured: Long, val accuracy: Float, val provider: String,
) {
    fun valid(now: Long) = lat in -90.0..90.0 && lon in -180.0..180.0 &&
        measured > 0 && now - measured in 0 until 900_000L &&
        accuracy in 0f..2000f && provider.isNotBlank()

    fun uncertain(now: Long) = now - measured >= 300_000L || accuracy > 1000f
}

internal enum class RadarAge { Current, Delayed, Stale, Expired }

internal fun radarAge(scan: Instant, now: Instant): RadarAge =
    when (Duration.between(scan, now).seconds) {
        in 0L..299L -> RadarAge.Current
        in 300L..599L -> RadarAge.Delayed
        in 600L..1799L -> RadarAge.Stale
        else -> RadarAge.Expired
    }

internal fun stormEstimate(id: String, arrival: Instant, now: Instant): String? {
    val seconds = Duration.between(now, arrival).seconds
    return if (seconds <= 0) null else "Storm $id · ~${(seconds + 59) / 60} min"
}
