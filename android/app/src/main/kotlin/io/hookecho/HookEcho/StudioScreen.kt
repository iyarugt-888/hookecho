package io.hookecho.HookEcho

import android.content.Context
import android.graphics.Typeface
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.widget.LinearLayout
import android.widget.ScrollView
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** How the chosen watch stands. Only [Ready] has answered in this protocol. */
internal enum class WatchLink { Checking, Ready, Silent, Away, Outdated, NoServices }

internal data class StudioWatch(val id: String, val name: String, val link: WatchLink)

internal data class StudioState(
    val watches: List<StudioWatch>,
    val chosen: StudioWatch?,
    val desk: RuleDesk?,
    /** The slot being edited, or -1 for the list. */
    val slot: Int = -1,
    val now: Long,
    /** The preview on screen came from the watch since this screen opened. */
    val live: Boolean = false,
    val asking: Boolean = false,
    val previewNote: String = "",
    /** A number still being typed. */
    val unfinished: Boolean = false,
)

internal interface StudioActions {
    fun close() {}
    fun chooseWatch() {}
    fun check() {}
    fun open(slot: Int) {}
    fun change(form: RuleForm, typing: Boolean) {}
    fun unfinished(yes: Boolean) {}
    fun save() {}
    fun hold() {}
    fun discard() {}
    fun restore(rule: String) {}
    fun reset() {}
    fun duplicate() {}
    fun useWatch() {}
    fun replaceWatch() {}
}

internal fun ruleTime(epoch: Long, zone: ZoneId = ZoneId.systemDefault()): String =
    DateTimeFormatter.ofPattern("MMM d, h:mm a", Locale.US).withZone(zone).format(Instant.ofEpochSecond(epoch))
        .replace(" AM", " am").replace(" PM", " pm")

internal fun linkText(w: StudioWatch?) = when (w?.link) {
    null -> "Choose the watch to set up."
    WatchLink.Checking -> "Asking the watch…"
    WatchLink.Ready -> "Connected and up to date"
    WatchLink.Silent -> "No answer. Check that it is nearby and HookEcho is installed on it."
    WatchLink.Away -> "Not connected. You can still edit drafts here."
    WatchLink.Outdated -> "Update HookEcho on this watch to edit its complications from here. They still work on the watch."
    WatchLink.NoServices -> "The watch service on this phone did not answer."
}

/** What a slot's state is called, and whether it needs a person. */
internal fun statusText(desk: RuleDesk, i: Int): Pair<String, Boolean> = when (desk.status(i)) {
    RuleDesk.Status.Unknown -> "Not read yet" to false
    RuleDesk.Status.Empty -> "Not set" to false
    RuleDesk.Status.Saved -> "Saved on the watch" to false
    RuleDesk.Status.Draft -> (if (desk.slots[i].draft?.rule == null) "Reset not sent" else "Draft, not on the watch") to true
    RuleDesk.Status.Waiting -> "Waiting for the watch" to true
    RuleDesk.Status.Conflict -> "Changed on the watch too" to true
    RuleDesk.Status.Refused -> "Not saved" to true
    RuleDesk.Status.Unreadable -> "Made by another version" to true
}

internal fun syncText(s: RuleDesk.Slot): String {
    val seen = s.seen ?: return "Connect the watch once to read it."
    val from = when {
        seen.rev == 0L -> ""
        seen.cleared -> "Cleared on the ${seen.by.ifEmpty { "watch" }}" + (if (seen.at > 0) " " + ruleTime(seen.at) else "") + ". "
        else -> "Set on the ${seen.by.ifEmpty { "watch" }}" + (if (seen.at > 0) " " + ruleTime(seen.at) else "") + ". "
    }
    return from + "Confirmed ${ruleTime(s.seenAt)}." + if (s.behind) " The watch has a newer one." else ""
}

/** Draws the studio. It reads [StudioState] and calls [StudioActions]; it decides nothing. */
internal class StudioScreen(context: Context, private val go: StudioActions) {
    private val kit = StudioKit(context)
    private val ink = kit.ink
    val dark get() = ink.dark
    private val wide = context.resources.configuration.run { screenWidthDp >= 600 && screenWidthDp > screenHeightDp }
    val root = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        setBackgroundColor(ink.base)
    }
    private val scrolls = HashMap<String, ScrollView>()
    private var shown = -2
    private lateinit var head: LinearLayout
    private lateinit var body: LinearLayout
    private lateinit var foot: LinearLayout
    private lateinit var state: StudioState

    private fun scroll(key: String, inside: View) = ScrollView(root.context).apply {
        id = if (key == "main") MAIN else SIDE
        addView(inside)
        scrolls[key] = this
    }

    fun draw(s: StudioState) {
        state = s
        if (shown != s.slot || !::head.isInitialized) {
            shown = s.slot
            root.removeAllViews()
            head = kit.column(); body = kit.column(); foot = kit.column()
            fun margins(c: LinearLayout) = c.apply { setPadding(kit.dp(16), kit.dp(12), kit.dp(16), kit.dp(16)) }
            if (wide && s.slot >= 0) {
                val side = margins(kit.column()).apply { addView(head); addView(foot) }
                root.addView(scroll("side", side), LinearLayout.LayoutParams(0, MATCH_PARENT, 5f))
                root.addView(scroll("main", margins(kit.column()).apply { addView(body) }), LinearLayout.LayoutParams(0, MATCH_PARENT, 6f))
            } else {
                val all = margins(kit.column()).apply { addView(head); addView(body); addView(foot) }
                root.addView(scroll("main", all), LinearLayout.LayoutParams(0, MATCH_PARENT, 1f))
            }
        }
        val reading = root.findFocus()?.tag
        head.removeAllViews(); body.removeAllViews(); foot.removeAllViews()
        if (s.slot < 0) list() else {
            top()
            fields()
            actions()
        }
        // The controls were made again: put a screen reader or a keyboard back where it was.
        (last ?: reading)?.let { tag -> root.findViewWithTag<View>(tag)?.let { v ->
            if (last != null) v.performAccessibilityAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS, null)
            if (root.isInTouchMode.not()) v.requestFocus()
        } }
        last = null
    }

    private var last: String? = null
    private fun change(from: String, f: RuleForm) { last = from; go.change(f, false) }

    /** While typing, everything but the fields: replacing those would close the keyboard. */
    fun drawAround(s: StudioState) {
        state = s
        head.removeAllViews(); foot.removeAllViews()
        top()
        actions()
    }

    private fun title(text: String, back: String): Unit = with(kit) {
        head.line(text, 24f, ink.text, bold = true, top = 4).also { heading(it) }
        head.action(back) { go.close() }
        head.addView(View(context), LinearLayout.LayoutParams(1, dp(12)))
    }

    private fun list(): Unit = with(kit) {
        val s = state
        title("Custom complications", "Back to Connected watch")
        val desk = s.desk
        head.card(s.chosen?.name ?: "Your watch", if (s.chosen?.link in setOf(WatchLink.Silent, WatchLink.Outdated, WatchLink.NoServices)) ink.caution else null) {
            line(linkText(s.chosen), color = if (s.chosen?.link == WatchLink.Ready) ink.good else ink.quiet)
            action(if (s.chosen == null) "Choose a watch" else "Choose another watch", main = s.chosen == null) { go.chooseWatch() }
            if (s.chosen != null) action("Check again") { go.check() }
        }
        if (desk != null) for (i in desk.slots.indices) slot(desk, i)
        body.card("Put one on a watch face") {
            line("1. On the watch, touch and hold the face, then choose Edit or Customize.")
            line("2. Go to Complications and pick a place that takes short or long text.")
            line("3. Choose HookEcho, then Custom A, B, C or D.")
            line("Each letter shows the same rule on every face. HookEcho cannot place it for you; the watch only lets you do that.", top = 10)
        }
        body.card("What they can do") {
            for ((name, rule) in desk?.catalog?.presets.orEmpty().take(4)) {
                val form = RuleForm.of(rule, desk!!.catalog!!) ?: continue
                line(name, color = ink.text, top = 8)
                line(form.sentence(desk.catalog!!) + ".", 14f, top = 1)
            }
            line("They only change what the face shows. They never warn or notify, and a blank or expired one does not mean it is safe.", 14f, top = 12)
        }
    }

    private fun slot(desk: RuleDesk, i: Int): Unit = with(kit) {
        val (status, attention) = statusText(desk, i)
        val slot = desk.slots[i]
        body.card(RuleLink.name(i)) {
            line(status, color = if (attention) ink.caution else if (desk.status(i) == RuleDesk.Status.Saved) ink.good else ink.quiet, bold = true, top = 2)
            val c = desk.catalog
            fun words(rule: String?) = when {
                rule == null -> "Nothing. The face shows Edit."
                c == null -> "A rule this phone cannot show yet."
                else -> RuleForm.of(rule, c)?.let { "${it.title} · ${it.sentence(c)}." } ?: "A rule this phone cannot show in full. It is left as it is."
            }
            if (slot.seen != null) line((if (slot.draft != null) "On the watch: " else "") + words(slot.seen?.rule), color = ink.text)
            slot.draft?.let { line("Your draft: " + if (it.rule == null) "Reset this slot." else words(it.rule), color = ink.text, top = 8) }
            slot.draft?.problem?.takeIf { it.isNotEmpty() }?.let { line(it, color = ink.caution) }
            line(syncText(slot), 13f, top = 8)
            action(when {
                desk.status(i) == RuleDesk.Status.Unreadable -> "Look at ${RuleLink.name(i)}"
                slot.seen?.rule == null && slot.draft == null -> "Set up ${RuleLink.name(i)}"
                else -> "Edit ${RuleLink.name(i)}"
            }, no = if (c == null || slot.seen == null) "Connect the watch once first" else "") { go.open(i) }
        }
    }

    private val form get() = state.desk!!.run { catalog?.let { RuleForm.of(current(state.slot), it) } }

    private fun top(): Unit = with(kit) {
        val desk = state.desk!!
        val i = state.slot
        val slot = desk.slots[i]
        val c = desk.catalog!!
        title(RuleLink.name(i), "All complications")
        if (desk.status(i) == RuleDesk.Status.Conflict) head.card("Changed on the watch too", ink.caution) {
            line("Since you started this draft, the watch's ${RuleLink.name(i)} has become:")
            line(slot.seen?.rule?.let { r -> RuleForm.of(r, c)?.let { "${it.title} · ${it.sentence(c)}." } ?: "A rule this phone cannot show in full." }
                ?: "Cleared.", color = ink.text)
            line(syncText(slot), 13f)
            action("Use the watch's", main = true) { go.useWatch() }
            line("Your draft stays available under Restore.", 13f)
            action("Replace it with my draft", no = if (slot.seen?.known == false) "This version of the watch app cannot read that rule, so it is left alone." else "") { go.replaceWatch() }
        }
        val rule = desk.current(i)
        if (slot.draft?.let { it.rule == null } == true) head.card("Reset") {
            line("${RuleLink.name(i)} will show Edit on the face once the watch confirms.")
        } else if (form != null) head.card("Preview") { preview(slot, rule) }
        Unit
    }

    /** What the face will read, as the watch works it out. The phone never works one out itself. */
    private fun LinearLayout.preview(slot: RuleDesk.Slot, rule: String?): Unit = with(kit) {
        val p = slot.preview?.takeIf { slot.previewRule == rule }
        val away = state.chosen?.link != WatchLink.Ready
        if (p == null) {
            line(when {
                state.unfinished -> "Finish the number to see a preview."
                state.asking || state.chosen?.link == WatchLink.Checking -> "Asking the watch…"
                state.previewNote.isNotEmpty() -> state.previewNote
                away -> "No preview. The watch works this out, and it is not connected."
                else -> "No preview yet."
            })
            return@with
        }
        val expired = p.until in 1..state.now
        val bad = p.state == "Stale" || p.state == "Missing"
        line(when {
            state.live && !expired -> "Live from the watch"
            state.live -> "Expired. Asking again…"
            else -> "Saved preview from ${ruleTime(slot.previewAt)}" + if (expired) ", since expired" else ""
        }, 13f, if (state.live && !expired) ink.good else ink.caution)
        val row = LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL; gravity = Gravity.CENTER_VERTICAL }
        row.addView(column().apply {
            gravity = Gravity.CENTER
            background = android.graphics.drawable.GradientDrawable().apply { setColor(0xff000000.toInt()); cornerRadius = dp(22).toFloat() }
            minimumHeight = dp(76)
            setPadding(dp(8), dp(8), dp(8), dp(8))
            fun centred(t: String, size: Float, color: Int) = line(t, size, color, top = 0).also { it.gravity = Gravity.CENTER; it.maxLines = 1 }
            centred(p.short, 21f, 0xfff1efe8.toInt()).typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            centred(p.title, 12f, 0xffa8b4c1.toInt())
            contentDescription = "Short text: ${p.short}, title ${p.title}"
        }, LinearLayout.LayoutParams(dp(104), WRAP_CONTENT))
        row.addView(column().apply {
            line("Long text", 13f, top = 0)
            line(p.long, 16f, ink.text, top = 1)
            line(p.longTitle, 13f, top = 1)
        }, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f).apply { leftMargin = dp(14) })
        addView(row, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { topMargin = dp(8) })
        if (bad) line(if (p.state == "Stale") "The watch's data is too old to use. Neither Then nor Otherwise is shown." else
            "The watch has no data for this yet. Neither Then nor Otherwise is shown.", color = ink.caution, top = 10)
        val facts = listOf("From" to p.source, "For" to p.valid, "Shown until" to p.expires).filter { it.second.isNotEmpty() }
        if (facts.isNotEmpty()) line(facts.joinToString("\n") { (a, b) -> "$a $b" }, 14f, top = 10)
        if (p.valid.isNotEmpty() || p.expires.isNotEmpty()) line("Times are the watch's local time.", 13f)
    }

    private fun fields() {
        val desk = state.desk!!
        val c = desk.catalog!!
        val f = form
        if (desk.slots[state.slot].draft?.let { it.rule == null } == true) return
        if (f == null) return unreadable(desk.slots[state.slot])
        with(kit) {
            val m = f.metric(c)
            body.card("Reading") {
                action("Start from a preset") {
                    choose("Presets", c.presets.map { (name, r) -> Pick(name, RuleForm.of(r, c)?.sentence(c).orEmpty(),
                        if (RuleForm.of(r, c) == null) "Not available" else "") }) { change("Start from a preset", RuleForm.of(c.presets[it].second, c)!!) }
                }
                setting("Source", c.sources.first { it.id == m.source }.run { if (note.isEmpty()) label else "$label · $note" }) {
                    choose("Source", c.sources.map { s ->
                        val all = c.metrics.values.filter { it.source == s.id }
                        Pick(s.label, s.note, all.firstOrNull()?.missing.orEmpty().takeIf { all.all { it.missing.isNotEmpty() } }.orEmpty(), s.id == m.source)
                    }) { i -> if (c.sources[i].id != m.source) change("Source", f.reading(c.metrics.values.first { it.source == c.sources[i].id }, c)) }
                }
                val readings = c.metrics.values.filter { it.source == m.source }.distinctBy { it.label }
                setting("Reading", m.label) {
                    choose("Reading", readings.map { Pick(it.label, it.unit.ifEmpty { it.noCompare }, it.missing, it.label == m.label) }) { i ->
                        if (readings[i].label != m.label) change("Reading", f.reading(readings[i], c))
                    }
                }
                val units = c.units(m)
                if (units.size > 1) {
                    chips("Unit", units.map { Pick(it.unit, chosen = it.id == m.id) }) { change("Unit/$it", f.reading(units[it], c)) }
                    if (f.compares(c)) line("Changing the unit starts the rule again, so a threshold is never read in the wrong unit.", 13f)
                }
                if (m.gauge.isNotEmpty()) line("Gauge ${f.gauge}" + if (f.gauge != m.gauge) ". The watch now pins ${m.gauge}; choose the reading again to use it." else "", 14f)
                chips("Decimals", (0..c.digitsMax).map { Pick("$it", chosen = f.digits == it) }) { change("Decimals/$it", f.copy(digits = it)) }
            }
            body.card("When") {
                setting("Time", c.window(f.window)!!.label, if (m.hourly) "" else "The latest reading. Only hourly sources have other times.") {
                    choose("Time", c.windows.map { w -> Pick(w.label, if (w.count > 1) "Includes this hour" else "", f.windowNote(w, c), w.id == f.window) }) {
                        change("Time", f.window(c.windows[it]))
                    }
                }
                val now = c.tests.first { it.id == f.test }
                setting("If", if (f.compares(c)) "${now.label} (${now.note})" else now.label) {
                    choose("If ${m.label.lowercase()} is", c.tests.map { t ->
                        Pick(t.label, t.note, if (t.id == c.always) "" else m.noCompare, t.id == f.test) }) { change("If", f.compare(c.tests[it].id, c)) }
                }
                if (f.compares(c)) number("Threshold", LIMIT, f.limit, f.modelUnit.ifEmpty { m.unit }, c) { v, g -> g.copy(limit = v) }
                val no = f.secondNote(c)
                if (no.isNotEmpty()) setting("Second condition", "", no) {}
                else {
                    val joins = listOf(null) + c.joins.map { it.id }
                    chips("Second condition", listOf(Pick("None", chosen = f.second == null)) + c.joins.map { Pick(it.label, chosen = f.second?.join == it.id) }) {
                        change("Second condition/$it", f.join(joins[it], c))
                    }
                    val two = f.second
                    if (two != null) {
                        val m2 = c.metrics.getValue(two.field)
                        line(c.joins.first { it.id == two.join }.note + ", at the same time and place.", 13f)
                        val options = c.metrics.values.filter { it.source == m.source }
                        setting("Second reading", "${m2.label} · ${m2.unit}") {
                            choose("Second reading", options.map { Pick(it.label, it.unit, chosen = it.id == two.field) }) { i ->
                                // A number from another unit would be a different test.
                                if (options[i].id != two.field) change("Second reading", f.copy(second = two.copy(field = options[i].id, limit = 0.0)))
                            }
                        }
                        val real = c.tests.filter { it.id != c.always }
                        setting("Second comparison", real.first { it.id == two.test }.run { "$label ($note)" }) {
                            choose("If ${m2.label.lowercase()} is", real.map { Pick(it.label, it.note, chosen = it.id == two.test) }) {
                                change("Second comparison", f.copy(second = two.copy(test = real[it].id)))
                            }
                        }
                        number("Second threshold", LIMIT2, two.limit, m2.unit, c) { v, g -> g.copy(second = g.second?.copy(limit = v)) }
                    }
                }
            }
            body.card("What it shows") {
                output(if (f.compares(c)) "Then" else "Show", THEN, f.yes, f, c) { t, g -> g.copy(yes = t) }
                if (f.compares(c)) output("Otherwise", ELSE, f.no, f, c) { t, g -> g.copy(no = t) }
                line("Short text fits about 7 characters. In your own text, {v} is the number, {u} its unit and {t} the local time.", 13f, top = 10)
            }
            body.card("On the face") {
                field("Short title", TITLE, f.title, c.titleMax, false) { t ->
                    form?.let { go.change(it.copy(title = t), true) }
                    if (t.isEmpty()) "Give it a short title" else ""
                }
                setting("Tap opens", c.taps.first { it.id == f.tap }.let { if (it.id == c.taps[0].id) "The reading's own screen" else it.label }) {
                    choose("Tap opens", c.taps.map { Pick(if (it.id == c.taps[0].id) "The reading's own screen" else it.label, chosen = it.id == f.tap) }) {
                        change("Tap opens", f.copy(tap = c.taps[it].id))
                    }
                }
            }
            Unit
        }
    }

    private fun LinearLayout.number(name: String, id: Int, value: Double, unit: String, c: RuleCatalog, set: (Double, RuleForm) -> RuleForm) {
        with(kit) { field(name, id, RuleForm.number(value), 12, true, unit) { t ->
            val v = t.replace(',', '.').toDoubleOrNull()
            val problem = if (v == null) "Enter a number" else if (v !in -c.limitMax..c.limitMax) "That is out of range" else ""
            if (problem.isEmpty()) form?.let { go.change(set(v!!, it), true) }
            go.unfinished(problem.isNotEmpty())
            problem
        } }
    }

    private fun LinearLayout.output(name: String, id: Int, value: String, f: RuleForm, c: RuleCatalog, set: (String, RuleForm) -> RuleForm) = with(kit) {
        val m = f.metric(c)
        val other = value.takeIf { it.startsWith(RuleCatalog.OTHER) }?.let { c.metrics.getValue(it.removePrefix(RuleCatalog.OTHER)) }
        val fixed = c.outputs.firstOrNull { it.id == value }
        setting(name, other?.let { "${it.label} · ${it.unit}" } ?: fixed?.label ?: "Your own text") {
            val outputs = c.outputs.map { Pick(it.label, if (it.id.startsWith("{")) "" else "Fixed text",
                if (it.id == "{d}" && !m.direction) "Only for wind direction and storms" else "", it.id == value) }
            choose(name, outputs + Pick("Another reading…", "Same place, same time", if (m.alternate) "" else "Not available for this source", other != null) +
                Pick("Your own text…", "Up to ${c.textMax} characters", chosen = other == null && fixed == null)) { i ->
                when (i) {
                    outputs.size -> {
                        val all = f.alternates(c)
                        choose("$name, show", all.map { Pick(it.label, it.unit, chosen = it == other) }) { change(name, set(RuleCatalog.OTHER + all[it].id, f)) }
                    }
                    outputs.size + 1 -> if (other != null || fixed != null) change(name, set((fixed?.takeUnless { it.id.startsWith("{") }?.label ?: "Yes") + " {v}{u}", f))
                    else -> change(name, set(c.outputs[i].id, f))
                }
            }
        }
        if (other == null && fixed == null) field("$name, your text", id, value, c.textMax, false) { t ->
            // "@field:" is how a rule names another reading, so it cannot start a phrase.
            val problem = if (t.isEmpty()) "Enter some text" else if (t.startsWith(RuleCatalog.OTHER)) "Text cannot start with ${RuleCatalog.OTHER}" else ""
            if (!t.startsWith(RuleCatalog.OTHER)) form?.let { go.change(set(t, it), true) }
            go.unfinished(problem.isNotEmpty())
            problem
        }
    }

    private fun unreadable(slot: RuleDesk.Slot): Unit = with(kit) {
        body.card("Read only", ink.caution) {
            line("This rule uses something this phone or watch version does not know. It is shown as the watch holds it and is never changed from here.")
            line(slot.seen?.rule?.let { r -> runCatching { org.json.JSONObject(r).toString(2) }.getOrDefault(r) }.orEmpty().ifEmpty { "Too long to show." },
                14f, ink.text, top = 10).apply { typeface = Typeface.MONOSPACE; setTextIsSelectable(true) }
            line("Update HookEcho on both devices to edit it, or clear the slot on the watch.", top = 10)
        }
    }

    private fun actions(): Unit = with(kit) {
        val desk = state.desk!!
        val i = state.slot
        val slot = desk.slots[i]
        val status = desk.status(i)
        val draft = slot.draft
        val f = form
        val ready = state.chosen?.link == WatchLink.Ready
        // An empty slot can take the rule it opens with as it is.
        val same = draft == null && slot.seen?.rule != null
        foot.card("Save") {
            val (text, attention) = statusText(desk, i)
            line(text, color = if (attention) ink.caution else if (status == RuleDesk.Status.Saved) ink.good else ink.quiet, bold = true)
            draft?.problem?.takeIf { it.isNotEmpty() }?.let { line(it, color = ink.caution) }
            line(syncText(slot), 13f)
            if (status == RuleDesk.Status.Unreadable) return@card
            if (status == RuleDesk.Status.Waiting) {
                line("Not confirmed. It is sent when the watch answers, for up to seven days, and only over the rule it was based on.")
                action("Try now", main = true) { go.save() }
                action("Stop sending") { go.hold() }
            } else action(if (ready || same) "Save to watch" else "Save when connected", main = true, no = when {
                same -> "Nothing to save"
                status == RuleDesk.Status.Conflict -> "Choose which rule to keep first"
                state.chosen?.link == WatchLink.Outdated -> "Update HookEcho on the watch first. Your draft is kept."
                state.unfinished -> "Finish what you are typing first"
                draft == null || draft.rule != null -> f?.problems(desk.catalog!!)?.firstOrNull().orEmpty()
                else -> ""
            }) { go.save() }
            if (draft != null) action(if (draft.rule == null) "Keep the rule" else "Discard draft") { go.discard() }
            slot.discarded?.takeIf { it != desk.current(i) }?.let { r -> action("Restore discarded draft") { go.restore(r) } }
            slot.previous?.takeIf { it != desk.current(i) }?.let { r -> action("Restore the previous rule") { go.restore(r) } }
            if (f != null && draft?.let { it.rule == null } != true) action("Copy to another slot") { go.duplicate() }
            if (slot.seen?.rule != null && draft?.let { it.rule == null } != true) action("Reset ${RuleLink.name(i)}") { go.reset() }
        }
    }

    companion object {
        // Fixed, so Android puts half-typed text and the scroll position back after a rotation.
        private const val MAIN = 0x7e0001
        private const val SIDE = 0x7e0002
        private const val LIMIT = 0x7e0003
        private const val LIMIT2 = 0x7e0004
        private const val THEN = 0x7e0005
        private const val ELSE = 0x7e0006
        private const val TITLE = 0x7e0007
    }
}
