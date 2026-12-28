package io.hookecho.HookEcho.wear

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Text
import java.time.Duration
import java.time.Instant

/** The pins as last read, and what can be done with them. The dashboard is given this and reads nothing. */
internal class PinBoard(
    val pins: List<Pin> = emptyList(),
    val models: Map<Int, ModelReading> = emptyMap(),
    val scans: Map<Int, Pair<Snapshot.Meta, Bitmap?>> = emptyMap(),
    val face: Int = 0,
    val every: Int = 180,
    /** Newer readings that have only their own hour yet. */
    val coming: Map<Int, ModelReading> = emptyMap(),
    val tasks: Map<Int, PinTask> = emptyMap(),
    val power: PinPower = PinPower(),
    val open: (Pin) -> Unit = {},
    val refresh: () -> Unit = {},
    val read: (Pin) -> Unit = {},
    val cancel: (Int) -> Unit = {},
    val change: (Pin) -> Unit = {},
    val remove: (Pin) -> Unit = {},
    val toFace: (Pin) -> Unit = {},
    val setEvery: (Int) -> Unit = {},
    val addModel: () -> Unit = {},
    val addRadar: () -> Unit = {},
) {
    fun find(card: Card) = (card as? PinCard)?.let { c -> pins.firstOrNull { it.id == c.id } }
    fun label(card: Card) = (card as? DashCard)?.label ?: find(card)?.title

    companion object {
        /** Files only. Off the main thread. */
        fun load(c: Context): PinBoard {
            val pins = PinStore.all(c)
            return PinBoard(pins,
                pins.filterIsInstance<ModelPin>().mapNotNull { p -> PinStore.model(c, p)?.let { p.id to it } }.toMap(),
                pins.filterIsInstance<RadarPin>().mapNotNull { p -> PinStore.radar(c, p)?.let { m ->
                    p.id to (m to PinStore.image(c, p, m)?.let { BitmapFactory.decodeFile(it.path) }) } }.toMap(),
                PinStore.face(c)?.id ?: 0, PinStore.every(c), tasks = PinQueue.load(c), power = PinPower.of(c))
        }
    }
}

/** Minutes ago, or how it is out of date. */
internal fun scanAge(scan: Instant, now: Instant): String {
    val m = Duration.between(scan, now).toMinutes().coerceAtLeast(0)
    return when (radarAge(scan, now)) {
        RadarAge.Current -> "$m min ago"
        RadarAge.Delayed -> "Delayed · $m min ago"
        RadarAge.Stale -> "Stale · $m min ago"
        RadarAge.Expired -> "Expired"
    }
}

@Composable
private fun PinBox(words: String, open: () -> Unit, content: @Composable () -> Unit) {
    CrownAction(open)
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(26.dp)).background(Ink.surface).clickable(onClick = open)
            .clearAndSetSemantics { contentDescription = words; role = Role.Button; onClick { open(); true } }
            .padding(horizontal = 16.dp, vertical = 7.dp),
    ) { content() }
}

/** A reading on its way: the new run's own value at the pinned hour, before there is anything to compare it with. */
internal fun ModelPin.comingText(r: ModelReading, s: WatchSettings): String {
    val hour = r.line.samples[view.lead]?.let { ChartMath.format(view.field.show(it.value, s), view.field.unit(s), view.field.decimals(s)) } ?: "no value"
    return "New ${cycleName(r.line.key.run).take(3)}: $hour · comparison next"
}

/**
 * The change at the pinned hour, both runs named and drawn, and the next hour that changes enough
 * to say. While a newer run is read, what was read last stays, under its own run and age.
 */
@Composable
internal fun ModelCard(pin: ModelPin, r: ModelReading?, s: WatchSettings, now: Instant, coming: ModelReading? = null, task: PinTask? = null, open: () -> Unit) {
    val g = pin.glance(r, s, now.epochSecond)
    val stale = g.state == ReadingState.Stale
    val fresh = coming?.let { pin.comingText(it, s) }
    val age = r?.takeIf { it.fits(pin) && now.epochSecond - it.line.read < 20 * 3600 }?.let { " · ${ageWords(now.epochSecond - it.line.read)}" }.orEmpty()
    val source = if (task?.state == TaskState.Reading) "${task.stage?.words ?: "Reading"}…" else g.source.replaceFirst(" · ", "$age · ").let { if (" · " in g.source) it else it + age }
    PinBox(listOfNotNull(g.title, g.value, if (g.minor) "Under your ${pin.leastText(s)}" else null, g.hour, g.runs, fresh, g.next, source).joinToString(". "), open) {
        Text(g.title, fontSize = 13.sp, color = accentColor, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(g.value, fontSize = if (g.state == ReadingState.Reading) 24.sp else 15.sp, fontWeight = FontWeight.Medium,
            color = if (stale) Ink.caution else if (g.minor) Ink.quiet else Ink.text, maxLines = 2)
        Text("${g.hour} · ${g.runs}", fontSize = 12.sp, color = if (stale) Ink.caution else Ink.quiet, maxLines = 2)
        if (g.series.isNotEmpty() && !stale) LineChart(g.series, "", 0, cursor = g.validAt, now = null, labels = false,
            modifier = Modifier.fillMaxWidth().height(30.dp).padding(vertical = 3.dp))
        fresh?.let { Text(it, fontSize = 12.sp, color = accentColor, maxLines = 2) }
        g.next?.let { Text(it, fontSize = 12.sp, color = Ink.text, maxLines = 2) }
        Text(source, fontSize = 11.sp, color = Ink.quiet, maxLines = 2)
    }
}

/** The pinned product where it was pinned: a real scan, its strongest gate near the centre, and its age. */
@Composable
internal fun RadarCard(pin: RadarPin, held: Pair<Snapshot.Meta, Bitmap?>?, s: WatchSettings, now: Instant, open: () -> Unit) {
    val age = held?.first?.let { radarAge(it.scan, now) }
    val meta = held?.first?.takeIf { age != RadarAge.Expired }
    val value = when {
        held == null -> "Not read yet"
        meta == null -> "Scan expired"
        !pin.product.hasStrength -> pin.product.label
        meta.strongest == null -> "No echo"
        else -> strongestText(meta, s.speedUnit) + " " + strongestUnit(meta, s.speedUnit)
    }
    val near = if (meta != null && pin.product.hasStrength) "Within ${Snapshot.NEAR_KM.toInt()} km of the pin" else null
    val source = when {
        held == null -> "Tap for the live map"
        else -> "Scan ${if (meta == null) WatchTime.date(held.first.scan) else WatchTime.time(held.first.scan)}" + if (meta == null) "" else " · ${scanAge(meta.scan, now)}"
    }
    PinBox(listOfNotNull(pin.title, value, near, source).joinToString(". "), open) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (meta != null) held.second?.let {
                Image(it.asImageBitmap(), null, Modifier.padding(end = 8.dp).size(46.dp).clip(CircleShape).background(Ink.raised).border(1.dp, Ink.line, CircleShape))
            }
            Column(Modifier.weight(1f)) {
                Text(pin.title, fontSize = 13.sp, color = accentColor, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(value, fontSize = 17.sp, fontWeight = FontWeight.Medium, maxLines = 2)
                near?.let { Text(it, fontSize = 11.sp, color = Ink.quiet, maxLines = 2) }
            }
        }
        Text(source, fontSize = 12.sp, color = if (meta == null || age == RadarAge.Current) Ink.quiet else Ink.caution, maxLines = 2)
    }
}

/** The dashboard's cards in their order. A tap on one opens what can be done with it. */
internal fun cardListRows(s: WatchSettings, update: (WatchSettings) -> Unit, board: PinBoard, edit: (Card) -> Unit) = buildList<Row> {
    add { ListHeader { Text("Dashboard cards") } }
    for (card in dashOrder(s, board)) {
        val at = s.cards.filter { board.label(it) != null }.indexOf(card)
        val label = board.label(card) ?: continue
        pick(if (at >= 0) "${at + 1} · $label" else label, if (at >= 0) "Move or hide" else "Hidden") { edit(card) }
    }
    add { ListHeader { Text("Pins · ${board.pins.size} of ${PinStore.LIMIT}") } }
    pick("Pin a model line", "Open its chart, then More", board.addModel)
    pick("Pin a radar product", "Products, last row", board.addRadar)
    if (board.pins.any { it is ModelPin }) pick("Read model pins", everyText(board.every)) {
        board.setEvery(PinStore.EVERY[(PinStore.EVERY.indexOf(board.every) + 1) % PinStore.EVERY.size])
    }
    pick("Reset cards", "All, in the first order") { update(s.copy(cards = board.pins.map { PinCard(it.id) } + DashCard.entries)) }
}

internal fun everyText(minutes: Int) = if (minutes == 0) "Only when open or asked" else "Every ${minutes / 60} h, not on low battery"

/** Shown cards in order, then the hidden ones. A card whose pin is gone is neither. */
internal fun dashOrder(s: WatchSettings, board: PinBoard): List<Card> =
    (s.cards + board.pins.map { PinCard(it.id) } + DashCard.entries).distinct().filter { board.label(it) != null }

internal fun cardRows(card: Card, s: WatchSettings, update: (WatchSettings) -> Unit, board: PinBoard, now: Long = 0, done: () -> Unit) = buildList<Row> {
    // Places are counted among what is shown: a card whose pin is gone must not swallow a move.
    val shown = s.copy(cards = s.cards.filter { board.label(it) != null })
    val at = shown.cards.indexOf(card)
    add { ListHeader { Text(board.label(card) ?: "Card") } }
    if (at > 0) pick("Move up", "Now ${at + 1} of ${shown.cards.size}") { update(shown.moveCard(card, -1)) }
    if (at in 0 until shown.cards.lastIndex) pick("Move down", "Now ${at + 1} of ${shown.cards.size}") { update(shown.moveCard(card, 1)) }
    if (at > 0) pick("Move to top", "First on the dashboard") { update(shown.withCard(card)) }
    add { Toggle("Shown", at >= 0) { on -> update(shown.copy(cards = if (on) shown.cards + card else shown.cards - card)) } }
    val pin = board.find(card)
    if (pin is ModelPin) {
        val v = pin.view
        info("${v.model.label} · hour ${v.lead} · " + (if (v.run == 0L) "latest run" else cycleName(v.run)) +
            " vs " + if (pin.before) "the run before" else "${v.pinModel.label} ${cycleName(v.pinRun)}")
        pick("Name changes from ${pin.leastText(s)}", if (pin.worth == null) "Usual for ${v.field.short.lowercase()} · tap to change" else "This pin · tap to change") { board.change(pin.nextWorth(s)) }
        if (pin.worth != null) pick("Usual threshold", pin.copy(worth = null).leastText(s)) { board.change(pin.copy(worth = null)) }
        add { Toggle("On the tile and face", board.face == pin.id) { board.toFace(pin) } }
    }
    if (pin != null) {
        val t = board.tasks[pin.id]
        pick(if (t?.open == true) "Cancel reading" else if (t?.state == TaskState.Failed) "Retry" else "Read now",
            taskText(t, pinNext(pin, board.models[pin.id]?.checked, board.every, board.power, now), board.power.online, now)) {
            if (t?.open == true) board.cancel(pin.id) else board.read(pin)
        }
    }
    if (pin != null) pick("Remove pin", pin.title) { board.remove(pin); done() }
}
