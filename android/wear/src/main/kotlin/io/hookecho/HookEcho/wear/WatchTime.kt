package io.hookecho.HookEcho.wear

import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeFormatterBuilder
import java.time.format.ResolverStyle
import java.time.temporal.ChronoField
import java.util.Locale

/** Presentation only. Resolve the watch zone at use time so travel doesn't pin the old offset. */
internal object WatchTime {
    private fun pattern(prefix: String) =
        DateTimeFormatterBuilder()
            .appendPattern(prefix + "h:mm ")
            .appendText(ChronoField.AMPM_OF_DAY, mapOf(0L to "am", 1L to "pm"))
            .toFormatter(Locale.US)

    private val clock = pattern("")
    private val dated = pattern("MMM d ")
    private val weekday = pattern("EEE ")
    private val archive = pattern("d MMM uuuu ")
    private val spc =
        DateTimeFormatter.ofPattern("uuuuMMddHHmm", Locale.US)
            .withResolverStyle(ResolverStyle.STRICT)

    fun time(at: Instant, zone: ZoneId = ZoneId.systemDefault()) = clock.format(at.atZone(zone))

    fun date(at: Instant, zone: ZoneId = ZoneId.systemDefault()) = dated.format(at.atZone(zone))

    fun day(at: Instant, zone: ZoneId = ZoneId.systemDefault()) = weekday.format(at.atZone(zone))

    fun full(at: Instant, zone: ZoneId = ZoneId.systemDefault()) = archive.format(at.atZone(zone))

    // SPC GeoJSON ISSUE, VALID and EXPIRE are UTC. Leave bulletin prose verbatim.
    fun outlook(raw: String, zone: ZoneId = ZoneId.systemDefault()): String {
        val at =
            runCatching {
                    if (raw.length == 12) LocalDateTime.parse(raw, spc).toInstant(ZoneOffset.UTC)
                    else Instant.parse(raw)
                }
                .getOrNull() ?: return "Unavailable"
        return date(at, zone)
    }

    fun expiry(end: Instant?, now: Instant, zone: ZoneId = ZoneId.systemDefault()): String {
        if (end == null) return "No end time given"
        if (end <= now) return "Expired"
        val label =
            if (end.atZone(zone).toLocalDate() == now.atZone(zone).toLocalDate()) time(end, zone)
            else date(end, zone)
        return "Until $label"
    }
}
