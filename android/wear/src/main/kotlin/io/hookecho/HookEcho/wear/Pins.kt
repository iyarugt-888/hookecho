package io.hookecho.HookEcho.wear

import android.content.Context
import android.util.AtomicFile
import java.io.File
import java.time.Instant
import java.time.ZoneId
import java.util.Locale
import kotlin.math.abs
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONArray
import org.json.JSONObject

/*
 * What a person pins to the dashboard from the screens that show it: a model line at an hour
 * against another run, or a radar product. Each watch keeps its own; none is sent anywhere. A pin
 * keeps its place, run choice, hour and field, and nothing stands in for any of them.
 */

/** A card's place in the dashboard's order: one of the built-in ones, or a pin. */
sealed interface Card { val name: String }

data class PinCard(val id: Int) : Card { override val name get() = "$PREFIX$id"
    companion object { const val PREFIX = "Pin:" }
}

sealed interface Pin { val id: Int; val title: String }

/**
 * A model line. [view] holds the reference when it is one certain run. With [before] it is the
 * newest earlier run that reaches the same hour, whichever that is when the line is read.
 */
data class ModelPin(override val id: Int, val view: ModelView, val before: Boolean) : Pin {
    override val title get() = view.title
}

data class RadarPin(override val id: Int, val site: String, val product: Product, val tilt: Int,
    val lat: Double, val lon: Double, val zoom: Double) : Pin {
    override val title get() = "$site ${product.short}" + if (tilt > 0) " · ${tiltLabel(tilt).lowercase()}" else ""
}

internal fun Pin.json(): JSONObject = JSONObject().put("id", id).also { o ->
    when (this) {
        is ModelPin -> o.put("model", view.json()).put("before", before)
        is RadarPin -> o.put("radar", JSONObject().put("site", site).put("product", product.name).put("tilt", tilt)
            .put("lat", lat).put("lon", lon).put("zoom", zoom))
    }
}

internal fun parsePin(o: JSONObject?): Pin? = runCatching {
    val id = requireNotNull(o).getInt("id")
    o.optJSONObject("radar")?.let { r ->
        val product = Product.valueOf(r.getString("product"))
        return@runCatching RadarPin(id, r.getString("site"), product, r.getInt("tilt").coerceIn(0, product.tilts - 1),
            r.getDouble("lat"), r.getDouble("lon"), r.getDouble("zoom"))
    }
    ModelPin(id, requireNotNull(ModelView.parse(o.getJSONObject("model"))), o.getBoolean("before"))
}.getOrNull()

/** What was read for a [ModelPin]: two lines, each naming its own run. */
data class ModelReading(val line: RunLine, val ref: RunLine?, val checked: Long, /** What the last check did not get. */ val why: String? = null) {
    fun json(): String = JSONObject().put("line", line.json()).put("ref", ref?.json()).put("checked", checked).put("why", why).toString()

    /** Read for this very pin: its place, field, model and, where they are chosen, its runs. */
    fun fits(p: ModelPin): Boolean {
        val v = p.view
        return line.key == v.key(line.key.run) && (v.run == 0L || line.key.run == v.run) &&
            (ref == null || if (p.before) ref.key.sameLine(line.key) && ref.key.run < line.key.run else ref.key == v.pin)
    }

    companion object {
        fun parse(text: String?): ModelReading? = runCatching {
            val o = JSONObject(requireNotNull(text))
            ModelReading(requireNotNull(RunLine.parse(o.getString("line"))), if (o.has("ref")) RunLine.parse(o.getString("ref")) else null,
                o.getLong("checked"), if (o.has("why")) o.getString("why") else null)
        }.getOrNull()
    }
}

/** How long a "latest" run may be called that: until a newer one is well overdue. */
internal val PointModel.lifetime: Long get() = if (this == PointModel.Gfs) 14 * 3600L else 6 * 3600L

/** The smallest change worth naming, in the file's own unit: 3 °F, 5 kt, 250 J/kg, 2 hPa, 1 and 2.5 mm. */
internal val PointField.meaningful: Double get() = when (this) {
    PointField.Temp, PointField.Dew -> 5 / 3.0
    PointField.Wind, PointField.Gust -> 5 / 1.943844
    PointField.Cape -> 250.0
    PointField.Pressure -> 200.0
    PointField.Rain -> 1.0
    PointField.Total -> 2.5
}

/** "▲ +3.2°F", or "No change" where it rounds to nothing. */
internal fun signed(v: Double, unit: String, decimals: Int): String {
    val size = ChartMath.format(abs(v), unit, decimals)
    val zero = ChartMath.format(0.0, unit, decimals)
    return if (size == zero) "No change" else (if (v > 0) "▲ +" else "▼ −") + size
}

/** What a card, the tile and the face say about a model pin at one moment. */
internal data class PinGlance(
    val state: ReadingState,
    val title: String,
    /** The change, or in words why there is none. */
    val value: String,
    /** The change alone in at most seven characters, or "—". */
    val short: String,
    val hour: String,
    val runs: String,
    val source: String,
    val next: String?,
    /** When this stops being true by itself. */
    val until: Long?,
    /** Its runs are named by date: it is history, or no longer the latest. */
    val dated: Boolean = false,
    val validAt: Long? = null,
    val series: List<ChartSeries> = emptyList(),
)

private fun dayRun(run: Long, now: Long) = cycleName(run).let { if (abs(now - run) < 72000) it.take(3) else it }

internal fun ModelPin.glance(r: ModelReading?, s: WatchSettings, now: Long, zone: ZoneId = ZoneId.systemDefault()): PinGlance {
    val field = view.field
    val unit = field.unit(s)
    val places = field.changeDecimals(s)
    val name = "${view.placeName} · ${field.short}"
    if (r == null || !r.fits(this)) return PinGlance(ReadingState.Missing, name, "Not read yet", "—", "Hour ${view.lead}",
        view.model.label, "${view.model.label} · tap to open", null, null)
    val run = r.line.key.run
    val valid = run + view.lead * 3600L
    val lasts = run + view.model.lifetime
    val over = valid + 1800
    // A run chosen by hand is history or will be: it stays, under its full date.
    val dated = view.run != 0L || now >= minOf(lasts, over)
    fun clock(t: Long) = if (dated || t - now > 20 * 3600L) WatchTime.date(Instant.ofEpochSecond(t), zone).replace(":00 ", " ") else hourText(t, zone)
    fun runName(t: Long) = if (dated) cycleName(t) else dayRun(t, now)
    val other = r.ref?.key
    val runs = "${view.model.label} ${runName(run)}" + if (other == null) "" else
        " vs " + (if (other.model == view.model) "" else other.model.label + " ") + runName(other.run)
    val source = "Read ${if (now - r.line.read < 20 * 3600L) WatchTime.time(Instant.ofEpochSecond(r.line.read), zone) else WatchTime.date(Instant.ofEpochSecond(r.line.read), zone)}" +
        (r.why?.let { " · $it" } ?: "")
    fun show(v: Double) = field.show(v, s)
    val change = r.ref?.let { RunChange.of(r.line, it) }
    val hours = (change as? RunChange.Yes)?.hours
    val at = hours?.firstOrNull { it.at == valid }
    val difference = at?.change?.let { show(at.now!!) - show(at.then!!) }
    val series = buildList {
        add(r.line.series(cycleName(run).take(3), s.accent.argb, ::show))
        if (hours != null) r.ref?.let { ref ->
            val span = r.line.times.first()..r.line.times.last()
            add(ref.copy(published = ref.published.filter { ref.key.run + it * 3600L in span }).series("vs " + cycleName(ref.key.run).take(3), PINNED, ::show))
        }
    }
    val base = PinGlance(ReadingState.Reading, name, "", "—", clock(valid), runs, source, null, null, dated, valid, series)
    if (view.run == 0L && now >= minOf(lasts, over)) return base.copy(state = ReadingState.Stale,
        value = if (now >= over) "That hour has passed" else "A newer run is due", short = "Stale")
    // A fixed run's hour ahead becomes one behind, and is dated from then on.
    val until = if (view.run == 0L) minOf(lasts, over) else over.takeIf { it > now }
    // Ahead of the clock, the first hour whose change is worth naming. An unread hour is not a small change.
    val ahead = hours.orEmpty().filter { it.at >= maxOf(now - 1800, run) && it.at != valid }
    val big = ahead.firstOrNull { abs(it.change ?: 0.0) >= field.meaningful }
    val gaps = ahead.count { it.change == null }
    val least = ChartMath.format(abs(show(field.meaningful) - show(0.0)), unit, places)
    val next = when {
        dated || ahead.isEmpty() -> null
        big != null -> "Next ${clock(big.at)} · ${signed(show(big.now!!) - show(big.then!!), unit, places)}"
        gaps > 0 -> "Others under $least · $gaps h missing"
        else -> "Under $least to ${clock(ahead.last().at)}"
    }
    if (difference == null) {
        val lead = "f%02d".format(Locale.ROOT, view.lead)
        val value = when {
            r.line.samples[view.lead] == null -> "No $lead in ${dayRun(run, now)}"
            other == null -> r.why ?: "No run to compare"
            change is RunChange.No -> change.why
            else -> "Hour missing in ${dayRun(other.run, now)}"
        }
        return base.copy(state = ReadingState.Missing, value = value, next = next, until = until)
    }
    val number = String.format(Locale.ROOT, "%.${places}f", abs(difference))
    val zero = number.toDouble() == 0.0
    val bare = (if (zero) "" else if (difference > 0) "+" else "−") + number
    val suffix = unit.takeIf { it.startsWith("°") }.orEmpty()
    return base.copy(value = signed(difference, unit, places), next = next, until = until,
        short = (bare + suffix).takeIf { it.length <= 7 } ?: bare.take(7))
}

/** The pins, their readings and what is on the tile: files and preferences on this watch only. */
internal object PinStore {
    const val LIMIT = 6
    val EVERY = listOf(0, 60, 180, 360)
    val changes = MutableStateFlow(0)

    private fun prefs(c: Context) = c.getSharedPreferences("dashboard_pins", Context.MODE_PRIVATE)
    private fun dir(c: Context) = File(c.filesDir, "pins").apply { mkdirs() }

    fun all(c: Context): List<Pin> {
        val a = runCatching { JSONArray(prefs(c).getString("pins", "[]")) }.getOrNull() ?: return emptyList()
        return (0 until minOf(a.length(), LIMIT)).mapNotNull { parsePin(a.optJSONObject(it)) }.distinctBy { it.id }
    }

    fun find(c: Context, id: Int?) = all(c).firstOrNull { it.id == id }

    /** Minutes between background readings of the model pins; 0 only when asked. */
    fun every(c: Context) = prefs(c).getInt("every", 180).takeIf { it in EVERY } ?: 180
    fun every(c: Context, minutes: Int) { prefs(c).edit().putInt("every", minutes).apply(); changes.value++; PinWorker.schedule(c) }

    /** The model pin on the tile and the face: the one chosen, or the first. */
    fun face(c: Context): ModelPin? = all(c).filterIsInstance<ModelPin>().let { m -> m.firstOrNull { it.id == prefs(c).getInt("face", -1) } ?: m.firstOrNull() }
    fun face(c: Context, id: Int) { prefs(c).edit().putInt("face", id).apply(); changes.value++; PinTile.refresh(c) }

    @Synchronized
    fun save(c: Context, pins: List<Pin>) {
        prefs(c).edit().putString("pins", JSONArray(pins.map { it.json() }).toString()).apply()
        val names = pins.map { it.id.toString() }.toSet()
        dir(c).listFiles().orEmpty().filter { it.name.substringBefore('.') !in names }.forEach { it.delete() }
        changes.value++
        PinWorker.schedule(c)
        PinTile.refresh(c)
    }

    /** A new pin with an unused number, or null when there is no room. The same thing is not pinned twice. */
    fun add(c: Context, make: (Int) -> Pin): Pin? {
        val have = all(c)
        have.firstOrNull { it == make(it.id) }?.let { return it }
        if (have.size >= LIMIT) return null
        // Never a number used before: an old tile or face may still name it.
        val id = prefs(c).getInt("last", 0) + 1
        prefs(c).edit().putInt("last", id).apply()
        return make(id).also { save(c, have + it) }
    }

    fun model(c: Context, p: ModelPin): ModelReading? = ModelReading.parse(text(c, p))?.takeIf { it.fits(p) }

    fun radar(c: Context, p: RadarPin): Snapshot.Meta? = text(c, p)?.let { Snapshot.Meta.parse(it) }
        ?.takeIf { it.matches(p.site, Snapshot.Selection(p.product, p.tilt)) && it.homeLat == p.lat && it.homeLon == p.lon }

    fun image(c: Context, p: RadarPin, m: Snapshot.Meta) = File(dir(c), "${p.id}.${m.scan.epochSecond}.png").takeIf { it.isFile }

    private fun file(c: Context, p: Pin) = AtomicFile(File(dir(c), "${p.id}.json"))
    private fun text(c: Context, p: Pin) = runCatching { file(c, p).readFully().decodeToString() }.getOrNull()

    /** Keep a reading, unless its pin was removed or changed while it was being read. */
    @Synchronized
    fun publish(c: Context, p: Pin, text: String, image: android.graphics.Bitmap? = null, scan: Long = 0): Boolean {
        if (find(c, p.id) != p) return false
        if (image != null) {
            File(dir(c), "${p.id}.$scan.png").outputStream().use { check(image.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)) }
            dir(c).listFiles().orEmpty().filter { it.name.startsWith("${p.id}.") && it.extension == "png" && it.name != "${p.id}.$scan.png" }.forEach { it.delete() }
        }
        val f = file(c, p)
        val out = f.startWrite()
        try { out.write(text.encodeToByteArray()); f.finishWrite(out) } catch (e: Exception) { f.failWrite(out); throw e }
        changes.value++
        return true
    }
}

/** The dashboard's order with [card] first, where a new pin goes. */
internal fun WatchSettings.withCard(card: Card) = copy(cards = listOf(card) + (cards - card))

/** [card] moved [by] places among the shown ones. */
internal fun WatchSettings.moveCard(card: Card, by: Int): WatchSettings {
    val at = cards.indexOf(card)
    val to = at + by
    if (at < 0 || to !in cards.indices) return this
    return copy(cards = cards.toMutableList().apply { add(to, removeAt(at)) })
}
