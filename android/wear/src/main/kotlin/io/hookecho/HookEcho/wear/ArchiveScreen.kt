package io.hookecho.HookEcho.wear

import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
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
enum class TimeField(val label: String) { Year("year"), Month("month"), Day("day"), Hour("hour"), Minute("minute"), Period("am/pm") }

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
            TimeField.Period -> if (n % 2 == 0) z else z.withHour((z.hour + 12) % 24)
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

    /** "3:05 pm": the time line, in local time. */
    fun timeText(t: Instant, zone: ZoneId): String =
        WatchTime.time(t, zone)

    /** "20 May 2025 3:05 pm": the map's archive caption. */
    fun captionText(t: Instant, zone: ZoneId = ZoneId.systemDefault()): String =
        WatchTime.full(t, zone)
}

/**
 * Archive mode: pick any date and time and the map loads the radar's scans up to it (the loop's
 * frames are the two hours before). Tap a part of the date or time, then turn the crown or tap the
 * steppers either side to change it.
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
    var t by rememberSaveable(stateSaver = Saver<Instant, Long>({ it.epochSecond }, Instant::ofEpochSecond)) { mutableStateOf(ArchiveTime.start(current, now)) }
    var field by rememberSaveable { mutableStateOf(TimeField.Day) }
    val tick = rememberTick()
    val steps = remember { CrownSteps(LIST_TICK_PX) }
    val fields = listOf(TimeField.Day, TimeField.Month, TimeField.Year, TimeField.Hour, TimeField.Minute, TimeField.Period)
    val choices = fields.map { it.label } + "Load" + (if (current != null) listOf("Live") else emptyList()) + "Cancel"
    var index by remember { mutableStateOf(fields.indexOf(field)) }
    // Without the select gesture the crown always changes the marked part: there is nothing to start.
    var adjusting by remember { mutableStateOf(!CrownTune.now.gesture) }
    fun edit(part: TimeField) {
        index = fields.indexOf(part)
        field = part
        adjusting = true
        steps.reset()
    }
    CrownInput(pinchStep = LIST_TICK_PX, onSelect = {
        steps.reset()
        when {
            adjusting -> adjusting = false
            index < fields.size -> edit(fields[index])
            choices[index] == "Load" -> onLoad(t)
            choices[index] == "Live" -> onLive()
            else -> onDismiss()
        }
    }) { px ->
        val n = steps.feed(px)
        if (n != 0) {
            tick()
            if (adjusting) t = ArchiveTime.step(t, field, n, now, zone)
            else {
                index = (index + n).coerceIn(choices.indices)
                fields.getOrNull(index)?.let { field = it }
            }
        }
    }
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val z: ZonedDateTime = t.atZone(zone)
        Column(
            Modifier.fillMaxSize().padding(top = 20.dp, start = 16.dp, end = 16.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text("Archive", fontSize = 14.sp, fontWeight = FontWeight.Bold)
            Text(when {
                !CrownTune.now.gesture -> "Setting the ${field.label}"
                adjusting -> "↻ ↺ ↻ Finish ${field.label}"
                else -> "↻ ↺ ↻ " + choices[index]
            }, fontSize = 10.sp, color = Ink.quiet)
            Spacer(Modifier.height(3.dp))
            Text(z.format(DateTimeFormatter.ofPattern("EEEE", Locale.getDefault())), fontSize = 11.sp, color = Ink.quiet)
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                Part(z.dayOfMonth.toString(), index < fields.size && field == TimeField.Day, TimeField.Day.label) { edit(TimeField.Day) }
                Part(z.format(DateTimeFormatter.ofPattern("MMM", Locale.getDefault())), index < fields.size && field == TimeField.Month, TimeField.Month.label) { edit(TimeField.Month) }
                Part(z.year.toString(), index < fields.size && field == TimeField.Year, TimeField.Year.label) { edit(TimeField.Year) }
            }
            fun nudge(n: Int) { tick(); edit(field); t = ArchiveTime.step(t, field, n, now, zone) }
            Row(Modifier.wrapContentWidth(unbounded = true), horizontalArrangement = Arrangement.spacedBy(2.dp), verticalAlignment = Alignment.CenterVertically) {
                StepButton("‹", "Earlier ${field.label}", width = 31.dp) { nudge(-1) }
                Part(((z.hour + 11) % 12 + 1).toString(), index < fields.size && field == TimeField.Hour, TimeField.Hour.label, big = true) { edit(TimeField.Hour) }
                Text(":", fontSize = 24.sp)
                Part("%02d".format(z.minute), index < fields.size && field == TimeField.Minute, TimeField.Minute.label, big = true) { edit(TimeField.Minute) }
                Part(if (z.hour < 12) "am" else "pm", index < fields.size && field == TimeField.Period, TimeField.Period.label) { edit(TimeField.Period) }
                StepButton("›", "Later ${field.label}", width = 31.dp) { nudge(1) }
            }
            Spacer(Modifier.height(2.dp))
            Row {
                CompactChip(
                    onClick = { onLoad(t) },
                    label = { Text("Load") },
                    colors = actionColors(),
                )
                if (current != null) {
                    CompactChip(onClick = onLive, label = { Text("Live") }, colors = rowColors(), modifier = Modifier.padding(start = 4.dp))
                }
            }
        }
    }
}

@Composable
private fun Part(text: String, selected: Boolean, name: String, big: Boolean = false, onClick: () -> Unit) {
    Text(
        text,
        fontSize = if (big) 26.sp else 16.sp,
        fontWeight = if (selected) FontWeight.Bold else FontWeight.Normal,
        color = if (selected) Color.Black else Color.White,
        modifier = Modifier
            .background(if (selected) Ink.select else Color(0x33FFFFFF), RoundedCornerShape(3.dp))
            .clickable(onClick = onClick)
            .semantics { contentDescription = "$name $text"; this.selected = selected }
            .padding(horizontal = 6.dp, vertical = 1.dp),
    )
}
