package io.hookecho.HookEcho.wear

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Chip
import androidx.wear.compose.material.ChipDefaults
import androidx.wear.compose.material.CompactChip
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Text
import java.time.Instant
import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.util.Locale

/** A part of the archive time the crown turns. */
enum class TimeField(val label: String) { Year("year"), Month("month"), Day("day"), Hour("hour"), Minute("minute") }

/** The archive picker's arithmetic, apart from the screen so it can be tested. */
object ArchiveTime {
    /** The earliest time offered: the Level 3 archive's own start is checked when loading. */
    val EARLIEST: Instant = Instant.parse("2000-01-01T00:00:00Z")

    /** Minutes a crown step moves the minute field. */
    const val MINUTE_STEP = 5L

    /** [t] moved [n] steps of [field] on the [zone]'s calendar, kept between [EARLIEST] and [now]. */
    fun step(t: Instant, field: TimeField, n: Int, now: Instant, zone: ZoneId): Instant {
        val z = t.atZone(zone)
        val moved = when (field) {
            TimeField.Year -> z.plusYears(n.toLong())
            TimeField.Month -> z.plusMonths(n.toLong())
            TimeField.Day -> z.plusDays(n.toLong())
            TimeField.Hour -> z.plusHours(n.toLong())
            TimeField.Minute -> z.plusMinutes(n * MINUTE_STEP)
        }.toInstant()
        return clamp(moved, now)
    }

    fun clamp(t: Instant, now: Instant): Instant = when {
        t > now -> now.truncatedTo(ChronoUnit.MINUTES)
        t < EARLIEST -> EARLIEST
        else -> t
    }

    /** Where the picker starts: the archive time shown, else an hour ago on a 5-minute mark. */
    fun start(current: Instant?, now: Instant): Instant =
        current ?: now.minusSeconds(3600).truncatedTo(ChronoUnit.MINUTES).let { it.minusSeconds((it.epochSecond / 60 % MINUTE_STEP) * 60) }

    /** "Tue 20 May 2025": the date line. */
    fun dateText(t: Instant, zone: ZoneId): String =
        DateTimeFormatter.ofPattern("EEE d MMM yyyy", Locale.getDefault()).withZone(zone).format(t)

    /** "15:05 CDT": the time line, with the zone it is in. */
    fun timeText(t: Instant, zone: ZoneId): String =
        DateTimeFormatter.ofPattern("HH:mm z", Locale.getDefault()).withZone(zone).format(t)

    /** "20 May 2025 15:05 CDT": the map's archive caption. */
    fun captionText(t: Instant, zone: ZoneId = ZoneId.systemDefault()): String =
        DateTimeFormatter.ofPattern("d MMM yyyy HH:mm z", Locale.getDefault()).withZone(zone).format(t)
}

/**
 * Archive mode: pick any date and time and the map loads the radar's scans up to it (the loop's
 * frames are the two hours before). Tap a part of the date or time, turn the crown to change it.
 */
@Composable
fun ArchiveScreen(
    current: Instant?,
    onLoad: (Instant) -> Unit,
    onLive: () -> Unit,
    onDismiss: () -> Unit,
    zone: ZoneId = ZoneId.systemDefault(),
    now: Instant = Instant.now(),
) {
    var t by remember { mutableStateOf(ArchiveTime.start(current, now)) }
    var field by remember { mutableStateOf(TimeField.Day) }
    val tick = rememberTick()
    val steps = remember { CrownSteps(LIST_TICK_PX) }
    CrownInput { px ->
        val n = steps.feed(px)
        if (n != 0) {
            val next = ArchiveTime.step(t, field, n, now, zone)
            if (next != t) {
                t = next
                tick()
            }
        }
    }
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val z: ZonedDateTime = t.atZone(zone)
        Column(
            Modifier.fillMaxSize().padding(top = 26.dp, start = 16.dp, end = 16.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text("Archive", fontSize = 14.sp, fontWeight = FontWeight.Bold)
            Text("Tap a part, turn the crown", fontSize = 10.sp, color = Color(0xFFB0B0B0))
            Spacer(Modifier.height(8.dp))
            Text(z.format(DateTimeFormatter.ofPattern("EEEE", Locale.getDefault())), fontSize = 11.sp, color = Color(0xFFB0B0B0))
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                Part(z.dayOfMonth.toString(), field == TimeField.Day) { field = TimeField.Day }
                Part(z.format(DateTimeFormatter.ofPattern("MMM", Locale.getDefault())), field == TimeField.Month) { field = TimeField.Month }
                Part(z.year.toString(), field == TimeField.Year) { field = TimeField.Year }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(2.dp), verticalAlignment = Alignment.CenterVertically) {
                Part("%02d".format(z.hour), field == TimeField.Hour, big = true) { field = TimeField.Hour }
                Text(":", fontSize = 24.sp)
                Part("%02d".format(z.minute), field == TimeField.Minute, big = true) { field = TimeField.Minute }
                Text(" " + z.format(DateTimeFormatter.ofPattern("z", Locale.getDefault())), fontSize = 11.sp, color = Color(0xFFB0B0B0))
            }
            Spacer(Modifier.height(6.dp))
            Chip(
                onClick = { onLoad(t) },
                label = { Text("Load this time") },
                colors = ChipDefaults.primaryChipColors(),
            )
            if (current != null) {
                CompactChip(onClick = onLive, label = { Text("Back to live") }, colors = ChipDefaults.secondaryChipColors(), modifier = Modifier.padding(top = 4.dp))
            }
        }
    }
}

@Composable
private fun Part(text: String, selected: Boolean, big: Boolean = false, onClick: () -> Unit) {
    Text(
        text,
        fontSize = if (big) 26.sp else 16.sp,
        fontWeight = if (selected) FontWeight.Bold else FontWeight.Normal,
        color = if (selected) Color.Black else Color.White,
        modifier = Modifier
            .background(if (selected) Color(0xFFFFC94D) else Color(0x33FFFFFF), RoundedCornerShape(8.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 6.dp, vertical = 1.dp),
    )
}
