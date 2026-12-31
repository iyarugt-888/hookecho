package io.hookecho.HookEcho.wear

import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.CompactChip
import androidx.wear.compose.material.Text
import java.io.IOException
import java.time.Instant
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/**
 * What the model workspace shows: a place, a model's field, the hour to open at, the run (0: the
 * latest) and the run it is held against (0: none). A pinned run is one run, whatever comes out later.
 */
data class ModelView(
    val lat: Double,
    val lon: Double,
    val place: String = "",
    val model: PointModel = PointModel.Hrrr,
    val field: PointField = PointField.Temp,
    val lead: Int = 6,
    val run: Long = 0,
    val pinModel: PointModel = model,
    val pinRun: Long = 0,
    val name: String = "",
) {
    fun key(run: Long) = RunKey(model, field, run, RunKey.near(lat), RunKey.near(lon))
    val pin get() = if (pinRun == 0L) null else key(pinRun).copy(model = pinModel)
    val title get() = name.ifEmpty { "$placeName · ${field.short}" }
    val placeName get() = place.ifEmpty { "%.2f, %.2f".format(Locale.ROOT, lat, lon) }

    /** A field the model lacks becomes one it has. */
    fun with(model: PointModel) = copy(model = model, field = if (field in model.fields) field else PointField.Temp, run = 0,
        pinRun = if (pinModel == this.model) 0 else pinRun)

    fun json(): JSONObject = JSONObject().put("lat", RunKey.near(lat)).put("lon", RunKey.near(lon)).put("place", place)
        .put("model", model.name).put("field", field.name).put("lead", lead).put("run", run)
        .put("pinModel", pinModel.name).put("pin", pinRun).put("name", name)

    companion object {
        val LEADS = listOf(1, 3, 6, 9, 12, 18, 24, 36, 48)

        fun parse(o: JSONObject?): ModelView? = runCatching {
            ModelView(requireNotNull(o).getDouble("lat"), o.getDouble("lon"), o.optString("place").take(24),
                PointModel.valueOf(o.getString("model")), PointField.valueOf(o.getString("field")), o.getInt("lead"),
                o.getLong("run"), PointModel.valueOf(o.getString("pinModel")), o.getLong("pin"), o.optString("name").take(24))
                .also { require(it.lat in -90.0..90.0 && it.lon in -180.0..180.0 && it.lead in 0..PointModel.MAX_LEAD && it.field in it.model.fields) }
        }.getOrNull()
    }
}

/** The last view and the named ones, on this watch only. */
internal object ModelShelf {
    const val LIMIT = 8
    private fun store(c: Context) = c.getSharedPreferences("model_workspace", Context.MODE_PRIVATE)
    fun last(c: Context) = ModelView.parse(runCatching { JSONObject(store(c).getString("last", "") ?: "") }.getOrNull())
    fun last(c: Context, v: ModelView) = store(c).edit().putString("last", v.json().toString()).apply()
    fun favorites(c: Context): List<ModelView> {
        val a = runCatching { JSONArray(store(c).getString("favorites", "[]")) }.getOrNull() ?: return emptyList()
        return (0 until minOf(a.length(), LIMIT)).mapNotNull { ModelView.parse(a.optJSONObject(it)) }
    }
    fun favorites(c: Context, all: List<ModelView>) = store(c).edit()
        .putString("favorites", JSONArray(all.take(LIMIT).map { it.json() }).toString()).apply()
}

/** "18Z 26 Dec": a run by its own clock, as forecasters name it. */
internal fun cycleName(run: Long): String =
    java.time.format.DateTimeFormatter.ofPattern("HH'Z' d MMM", Locale.US).withZone(java.time.ZoneOffset.UTC).format(Instant.ofEpochSecond(run))

internal fun ageWords(seconds: Long): String = when {
    seconds < 60 -> "just now"
    seconds < 5400 -> "${seconds / 60} min ago"
    seconds < 172800 -> "${Math.round(seconds / 3600.0)} h ago"
    else -> "${seconds / 86400} days ago"
}

/** The chart of one line, and of the run pinned beside it. */
@Composable
internal fun RunChart(view: ModelView, line: RunLine?, pinned: RunLine?, status: String?, settings: WatchSettings, now: Long,
    cursor: Long?, onCursor: (Long) -> Unit, dismiss: () -> Unit, rows: (close: () -> Unit) -> List<Row>) {
    val field = view.field
    val unit = field.unit(settings)
    val places = field.decimals(settings)
    val change = remember(line, pinned) { if (line == null || pinned == null) null else RunChange.of(line, pinned) }
    val hours = (change as? RunChange.Yes)?.hours?.associateBy { it.at }
    fun show(v: Double) = field.show(v, settings)
    fun difference(c: ChangeAt?): Double? = c?.change?.let { show(c.now!!) - show(c.then!!) }
    val finer = field.changeDecimals(settings)
    val accent = LocalLook.current.accent.argb
    val lines = buildList {
        line?.let { add(it.series(cycleName(it.key.run).take(3), accent, ::show)) }
        if (hours != null && pinned != null && line != null) {
            // Only its hours inside the first line's span: the rest has nothing to be compared with.
            val span = line.times.first()..line.times.last()
            add(pinned.copy(published = pinned.published.filter { pinned.key.run + it * 3600L in span })
                .series("vs " + (if (pinned.key.model == line.key.model) "" else pinned.key.model.label + " ") + cycleName(pinned.key.run).take(3), PINNED, ::show))
        }
    }
    val biggest = (change as? RunChange.Yes)?.biggest
    val why = (change as? RunChange.No)?.why
    ChartScreen(
        title = "${view.model.label} · ${field.label}",
        subtitle = status ?: why ?: line?.let { "Run ${cycleName(it.key.run).let { n -> if (now - it.key.run < 72000) n.take(3) else n }} · read ${ageWords(now - it.read)}" },
        series = lines,
        unit = unit,
        decimals = places,
        startAt = cursor ?: line?.let { it.key.run + view.lead * 3600L },
        now = now,
        onDismiss = dismiss,
        lead = ChartLead(
            headline = { t ->
                val v = line?.samples?.values?.firstOrNull { it.at == t }
                when {
                    line == null -> status ?: "Nothing read yet"
                    v == null -> "No value"
                    hours == null -> ChartMath.format(show(v.value), unit, places)
                    else -> difference(hours[t])?.let { signed(it, unit, finer) } ?: "No pinned hour"
                }
            },
            clock = { t ->
                val run = line?.key?.run ?: t
                "${ChartMath.timeLabel(t)} · ${cycleName(t).take(3)} · f%02d".format(Locale.ROOT, (t - run) / 3600)
            },
            onCursor = onCursor,
            jumps = biggest?.let { listOf(ChartJump("Biggest change", it.at, difference(it), spread = true)) }.orEmpty(),
            rows = rows,
        ),
    )
}

/** The pinned run's line, apart from every accent and from the cursor's amber. */
internal const val PINNED = 0xFFB9A6E8

/**
 * Model forecasts the watch reads for itself. [start] is what to open, when a screen asked for
 * something; otherwise it is as it was left. [places] are the ones to choose from.
 */
@Composable
internal fun ModelWorkspace(start: ModelView?, fallback: ModelView, places: List<Pair<String, DoubleArray>>, settings: WatchSettings,
    radar: () -> Unit, dismiss: () -> Unit, source: PointRuns? = null, pin: (ModelView) -> Unit = {}, held: ModelReading? = null) {
    val context = LocalContext.current
    val runs = remember { source ?: PointRuns.shared(context) }
    val saver = androidx.compose.runtime.saveable.Saver<ModelView, String>(
        { it.json().toString() }, { ModelView.parse(runCatching { JSONObject(it) }.getOrNull()) })
    var view by rememberSaveable(stateSaver = saver) { mutableStateOf(start ?: ModelShelf.last(context) ?: fallback) }
    var favorites by remember { mutableStateOf(ModelShelf.favorites(context)) }
    var stack by rememberSaveable { mutableStateOf(listOf(if (start != null) "chart" else "home")) }
    val page = stack.last()
    fun go(next: String) { stack = stack + next }
    fun back() { if (stack.size > 1) stack = stack.dropLast(1) else dismiss() }
    var cursor by rememberSaveable { mutableStateOf<Long?>(null) }
    /** The run "latest" meant when this was opened. A newer one is offered, never slipped in. */
    var latest by rememberSaveable { mutableLongStateOf(0L) }
    var line by remember { mutableStateOf(held?.line?.takeIf { it.key == view.key(view.run) }) }
    var pinned by remember { mutableStateOf(held?.ref?.takeIf { it.key == view.pin }) }
    var status by remember { mutableStateOf<String?>(null) }
    var cycles by remember { mutableStateOf<List<Cycle>?>(null) }
    var newer by remember { mutableStateOf<Long?>(null) }
    var pinModel by rememberSaveable { mutableStateOf(view.pinModel) }
    var refresh by remember { mutableIntStateOf(0) }
    var asked by remember { mutableIntStateOf(0) }
    var now by remember { mutableLongStateOf(System.currentTimeMillis() / 1000) }
    val screen = screenLifecycle()
    LaunchedEffect(screen) { while (true) { screen.shownDelay(30_000); now = System.currentTimeMillis() / 1000 } }
    fun change(next: ModelView) {
        if (next.copy(run = 0, pinRun = 0, name = "", lead = 0) != view.copy(run = 0, pinRun = 0, name = "", lead = 0)) line = null
        if (next.pin != view.pin) pinned = null
        if (next.model != view.model || next.run != view.run) { latest = 0; cursor = null }
        if (next.lead != view.lead) cursor = null
        view = next
        ModelShelf.last(context, next)
    }
    fun keepFavorites(all: List<ModelView>) { favorites = all; ModelShelf.favorites(context, all) }
    // Nothing is read behind a dark or covered screen.
    val window = LocalView.current
    var visible by remember { mutableStateOf(window.hasWindowFocus()) }
    DisposableEffect(window) {
        val l = android.view.ViewTreeObserver.OnWindowFocusChangeListener { visible = it }
        window.viewTreeObserver.addOnWindowFocusChangeListener(l)
        visible = window.hasWindowFocus()
        onDispose { if (window.viewTreeObserver.isAlive) window.viewTreeObserver.removeOnWindowFocusChangeListener(l) }
    }
    val protect = remember(favorites, view) { (favorites + view).mapNotNull { it.pin }.toSet() }
    val chart = "chart" in stack
    // Leaving, a dark screen or another choice stops the reading; what came is kept and used again.
    LaunchedEffect(view.key(view.run), view.pin, view.lead, refresh, chart && visible, now / 1800) {
        if (!chart || !visible) return@LaunchedEffect
        val force = refresh != asked
        val older = withContext(Dispatchers.IO) { runs.savedRuns(view.key(0)) }
        if (line == null) line = if (view.run != 0L) older.firstOrNull { it.key.run == view.run } ?: withContext(Dispatchers.IO) { runs.saved(view.key(view.run)) }
            else older.firstOrNull()
        val pin = view.pin
        if (pin != null) pinned = withContext(Dispatchers.IO) { runs.saved(pin) } ?: pinned?.takeIf { it.key == pin }
        try {
            val wanted = if (view.run != 0L) view.run else latest
            newer = null
            if (force || wanted == 0L || line?.key?.run != wanted || line?.complete != true) {
                status = "Checking runs…"
                val fits: (Cycle) -> Boolean = { if (wanted == 0L) it.ready(view.lead) else it.run == wanted }
                val cycle = runs.cycles(view.model, force, fits).firstOrNull(fits)
                asked = refresh
                // A run the server has dropped is still a chart when it was read before.
                if (cycle == null && (wanted == 0L || line?.key?.run != wanted))
                    throw IOException(if (wanted == 0L) "No run reaches ${view.lead} h yet" else "Run no longer published")
                if (cycle != null) {
                    if (view.run == 0L) latest = cycle.run
                    val key = view.key(cycle.run)
                    val name = cycleName(cycle.run).take(3)
                    // First the hour this is about in both runs, then the rest of each.
                    if (pin != null && runs.saved(key)?.samples?.containsKey(view.lead) != true) {
                        status = "Reading $name · hour ${view.lead}"
                        try {
                            runs.load(key, listOf(view.lead), view.lead, protect, part = true) { part -> if (line?.complete != true || line?.key == key) line = part }
                        } catch (_: IOException) { /* Asked for again with the rest, which says what is wrong. */ }
                    }
                    if (pin != null) {
                        val hour = ((cycle.run - pin.run) / 3600).toInt() + view.lead
                        val there = runs.cycles(pin.model) { it.run == pin.run }.firstOrNull { it.run == pin.run }?.leads.orEmpty()
                        if (hour in there && runs.saved(pin)?.samples?.containsKey(hour) != true) {
                            status = "Reading ${cycleName(pin.run).take(3)} · the same hour"
                            try { runs.load(pin, listOf(hour), hour, protect + key, part = true) { part -> pinned = part } } catch (_: IOException) { }
                        }
                    }
                    line = runs.load(key, cycle.leads, view.lead, protect) { part ->
                        status = "Reading $name · ${part.samples.size} of ${part.published.size} h"
                        // An older complete chart stays up until this one can take its place.
                        if (line?.complete != true || line?.key == key) line = part
                    }
                }
            } else if (view.run == 0L) {
                newer = runs.cycles(view.model) { it.ready(view.lead) }.firstOrNull { it.ready(view.lead) }?.run?.takeIf { it > wanted }
            }
            val first = line
            if (pin != null && first != null) {
                val published = runs.cycles(pin.model) { it.run == pin.run }.firstOrNull { it.run == pin.run }?.leads
                val hours = published.orEmpty().filter { pin.run + it * 3600L in first.times.first()..first.times.last() }
                if (hours.isNotEmpty()) {
                    val name = cycleName(pin.run).take(3)
                    pinned = runs.load(pin, hours, ((first.key.run - pin.run) / 3600).toInt() + view.lead, protect + first.key) { part ->
                        status = "Pinned $name · ${part.samples.size} of ${part.published.size} h"
                        pinned = part
                    }
                } else if (pinned == null)
                    throw IOException(if (published == null) "Pinned run no longer published" else "Pinned run shares no hour")
            }
            status = null
        } catch (e: IOException) {
            status = listOfNotNull(e.message?.takeIf { e.cause == null || it == "No connection" } ?: "No connection",
                line?.let { "read ${ageWords(now - it.read)}" }).joinToString(" · ")
        }
    }
    LaunchedEffect(page, pinModel, refresh) {
        val model = when (page) { "runs" -> view.model; "pin" -> pinModel; else -> return@LaunchedEffect }
        cycles = null
        cycles = try { runs.cycles(model) } catch (e: IOException) {
            status = "No connection"
            // What is kept can still be opened.
            runs.savedRuns(view.key(0).copy(model = model)).map { Cycle(it.key.run, it.published) }
        }
    }
    BackHandler(enabled = stack.size > 1) { back() }
    fun MutableList<Row>.radarRow() = pick("Radar", "Back to the map", radar)
    when (page) {
        "chart" -> RunChart(view, line, pinned, status ?: newer?.let { "${cycleName(it).take(3)} is out · More, Refresh" }, settings, now, cursor, { cursor = it }, ::back) { close -> buildList {
            if (view.pin != null) pick("Remove pinned run", cycleName(view.pinRun)) { change(view.copy(pinRun = 0)); close() }
            else pick("Compare with a run", "Pin one to see the change") { close(); pinModel = view.model; go("pin") }
            line?.key?.run?.let { run ->
                val hour = cursor?.let { ((it - run) / 3600).toInt() } ?: view.lead
                pick("Pin to dashboard", "f%02d · ".format(Locale.ROOT, hour) + if (view.pin != null) "vs ${cycleName(view.pinRun).take(3)}" else "vs the run before") {
                    pin(view.copy(lead = hour)); close()
                }
            }
            pick("Refresh", if (view.run == 0L) "Look for a newer run" else "Fixed run") { latest = 0; refresh++; close() }
            pick("Runs", if (view.run == 0L) "Latest" else cycleName(view.run)) { close(); go("runs") }
            pick("Settings", "Place · model · field · hour") { close(); go("setup") }
            pick("Save as favorite", view.title) { close(); go("name") }
            radarRow()
        } }
        "name" -> NameInput(view.title, ::back) { name ->
            val item = view.copy(name = name, run = 0)
            keepFavorites((listOf(item) + favorites.filter { it.name != name }).take(ModelShelf.LIMIT))
            view = view.copy(name = name)
            back()
        }
        else -> WeatherMenu("models-$page", buildList {
            when (page) {
                "home" -> addAll(modelHome(view, favorites, { next, to -> change(next); go(to) }, radar))
                "remove" -> {
                    add { ListHeader { Text("Remove a favorite") } }
                    for (f in favorites) pick(f.title, "Remove") { keepFavorites(favorites - f); if (favorites.size <= 1) back() }
                    pick("Done", "Keep the rest", ::back)
                }
                "setup" -> {
                    add { ListHeader { Text("View") } }
                    pick("Show chart", viewLine(view)) { if ("chart" in stack) stack = stack.take(stack.indexOf("chart") + 1) else go("chart") }
                    pick("Place", view.placeName) { go("place") }
                    pick("Model", "${view.model.label} · ${view.model.detail}") { go("model") }
                    pick("Field", view.field.label) { go("field") }
                    pick("Open at", "Hour ${view.lead}") { go("lead") }
                }
                "place" -> {
                    add { ListHeader { Text("Place") } }
                    for ((name, p) in places) pick(name, "%.2f, %.2f".format(Locale.ROOT, p[0], p[1])) {
                        change(view.copy(lat = RunKey.near(p[0]), lon = RunKey.near(p[1]), place = name.take(24))); back()
                    }
                }
                "model" -> {
                    add { ListHeader { Text("Model") } }
                    for (m in PointModel.entries) pick(m.label, m.detail + if (m == view.model) " · chosen" else "") { change(view.with(m)); back() }
                }
                "field" -> {
                    add { ListHeader { Text(view.model.label) } }
                    for (f in view.model.fields) pick(f.label, f.unit(settings) + if (f == view.field) " · chosen" else "") { change(view.copy(field = f)); back() }
                }
                "lead" -> {
                    add { ListHeader { Text("Open at hour") } }
                    for (h in ModelView.LEADS) pick("$h h", if (h > 18 && view.model == PointModel.Hrrr) "00, 06, 12 and 18Z runs" else "After the run") {
                        change(view.copy(lead = h)); back()
                    }
                }
                "runs", "pin" -> {
                    val pin = page == "pin"
                    val model = if (pin) pinModel else view.model
                    add { ListHeader { Text(if (pin) "Compare with" else "${model.label} runs") } }
                    if (pin) pick("Model", model.label) { pinModel = PointModel.entries[(pinModel.ordinal + 1) % PointModel.entries.size] }
                    else pick("Latest", "The newest that reaches ${view.lead} h") { change(view.copy(run = 0)); back() }
                    val shown = line?.key?.takeIf { it.model == model }?.run
                    if (pin && view.field !in model.fields) info("${model.label} has no ${view.field.label.lowercase()}")
                    else when {
                        cycles == null -> info("Checking runs…")
                        cycles!!.isEmpty() -> info(status ?: "No runs listed")
                        else -> for (c in cycles!!.filter { !pin || it.run != shown }.take(24)) {
                            val label = cycleName(c.run) + if (c.run == (if (pin) view.pinRun else view.run)) " · chosen" else ""
                            pick(label, "${WatchTime.day(Instant.ofEpochSecond(c.run))} · to ${c.leads.last()} h · ${ageWords(now - c.run)}") {
                                change(if (pin) view.copy(pinModel = model, pinRun = c.run) else view.copy(run = c.run))
                                back()
                            }
                        }
                    }
                }
            }
            if (page !in listOf("home", "remove")) pick("Back", "Return", ::back)
        }, ::back)
    }
}

/** The way in: the view as it was left, the favorites, a new one. */
internal fun modelHome(view: ModelView, favorites: List<ModelView>, open: (ModelView, String) -> Unit, radar: () -> Unit) = buildList<Row> {
    add { ListHeader { Text("Models on this watch") } }
    pick(view.title, viewLine(view)) { open(view, "chart") }
    for (f in favorites) if (f.name != view.name) pick("★ ${f.title}", viewLine(f)) { open(f, "chart") }
    pick("New view", "Place · model · field · hour") { open(view.copy(name = "", run = 0, pinRun = 0), "setup") }
    if (favorites.isNotEmpty()) pick("Remove a favorite", "${favorites.size} of ${ModelShelf.LIMIT} saved") { open(view, "remove") }
    pick("Radar", "Back to the map", radar)
    info("NOAA model values at one point, read without the phone.")
}

private fun viewLine(v: ModelView) = listOfNotNull(v.model.label, v.field.short, "${v.lead} h",
    if (v.pinRun != 0L) "vs ${cycleName(v.pinRun).take(3)}" else null).joinToString(" · ")

@Composable
private fun NameInput(initial: String, cancel: () -> Unit, save: (String) -> Unit) {
    var text by rememberSaveable { mutableStateOf(initial.take(24)) }
    val focus = remember { FocusRequester() }
    fun done() { if (text.isNotBlank()) save(text.trim()) }
    Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        Text("Favorite's name", fontSize = 13.sp, color = Ink.quiet)
        BasicTextField(text, { if (it.length <= 24) text = it },
            modifier = Modifier.fillMaxWidth(.76f).padding(vertical = 4.dp).focusRequester(focus)
                .background(Ink.raised, RoundedCornerShape(16.dp)).padding(10.dp),
            textStyle = TextStyle(color = Ink.text, textAlign = TextAlign.Center, fontSize = 14.sp),
            cursorBrush = SolidColor(Ink.select), singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done), keyboardActions = KeyboardActions(onDone = { done() }))
        CompactChip(onClick = ::done, enabled = text.isNotBlank(), label = { Text("Save") }, colors = actionColors())
        CompactChip(onClick = cancel, label = { Text("Cancel") }, colors = rowColors())
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
}
