package io.hookecho.HookEcho

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.widget.Button
import android.widget.LinearLayout
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import com.google.android.gms.wearable.CapabilityClient
import com.google.android.gms.wearable.Wearable

/**
 * Edits Custom A to D on one watch. The watch supplies what can be chosen, checks every rule,
 * works out every preview and holds the saved slots; this keeps drafts and asks.
 */
class ComplicationStudio : ComponentActivity(), StudioActions {
    private val timer = Handler(Looper.getMainLooper())
    private val previews = RulePreviews()
    private lateinit var screen: StudioScreen
    private var node: String? = null
    private var slot = -1
    private var link = WatchLink.Checking
    private var watches = emptyList<StudioWatch>()
    private var live = ""
    private var asking = false
    private var previewNote = ""
    private var unfinished = false
    private var round = 0
    private val files get() = RuleSync.files(this)
    private val desk get() = node?.let(files::find)
    private fun now() = System.currentTimeMillis() / 1000
    private val back = object : OnBackPressedCallback(false) {
        override fun handleOnBackPressed() = close()
    }
    private val changed: (String) -> Unit = { n ->
        if (n == node) {
            // Read what is new: a revision notice carries no rules.
            if (desk?.slots?.any { it.behind } == true && link == WatchLink.Ready) ask()
            draw()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        node = RuleSync.selected(this)
        slot = savedInstanceState?.getInt("slot", -1) ?: -1
        if (desk?.catalog == null) slot = -1
        screen = StudioScreen(this, this)
        screen.root.setOnApplyWindowInsetsListener { v, insets ->
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                val bars = insets.getInsets(android.view.WindowInsets.Type.systemBars() or
                    android.view.WindowInsets.Type.displayCutout() or android.view.WindowInsets.Type.ime())
                v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            }
            insets
        }
        if (!screen.dark && android.os.Build.VERSION.SDK_INT >= 30) window.insetsController?.setSystemBarsAppearance(LIGHT_BARS, LIGHT_BARS)
        setContentView(screen.root)
        onBackPressedDispatcher.addCallback(this, back)
        draw()
    }

    override fun onSaveInstanceState(out: Bundle) {
        out.putInt("slot", slot)
        super.onSaveInstanceState(out)
    }

    override fun onStart() {
        super.onStart()
        RuleSync.watch(changed)
        check()
        timer.postDelayed(tick, 30_000)
    }

    override fun onStop() {
        RuleSync.unwatch(changed)
        timer.removeCallbacksAndMessages(null)
        previews.drop()
        round++
        super.onStop()
    }

    // The watch reads its own caches, so asking again costs no download.
    private val tick = object : Runnable {
        override fun run() {
            if (link == WatchLink.Away || link == WatchLink.Silent) look()
            else if (slot >= 0 && !asking) preview(0)
            timer.postDelayed(this, 30_000)
        }
    }

    private fun state(): StudioState {
        val d = desk
        val rule = if (slot >= 0) d?.current(slot) else null
        return StudioState(watches, node?.let { StudioWatch(it, d?.name ?: "Watch", link) }, d, slot, now(),
            rule != null && live == rule, asking, previewNote, unfinished)
    }

    private fun draw() {
        back.isEnabled = slot >= 0
        // Never under the keyboard: a field being typed in is not replaced.
        if (currentFocus is android.widget.EditText && slot >= 0) screen.drawAround(state()) else screen.draw(state())
    }

    /** Runs [after] unless this screen has moved on, and gives up on the answer after a while. */
    private fun ask(node: String, ask: RuleAsk, after: (RuleReply?) -> Unit) {
        val mine = round
        var open = true
        fun finish(r: RuleReply?) {
            if (!open || mine != round) return
            open = false
            after(r)
        }
        timer.postDelayed({ finish(null) }, RuleLink.TIMEOUT)
        RuleSync.send(this, node, ask) { r -> runOnUiThread { finish(r) } }
    }

    override fun check() {
        round++
        asking = false
        link = WatchLink.Checking
        draw()
        look()
    }

    private fun look() {
        val mine = round
        find { list ->
            if (mine != round) return@find
            watches = list
            val here = list.firstOrNull { it.id == node }
            when {
                node == null -> {}
                here == null || here.link == WatchLink.Away -> link = WatchLink.Away
                here.link == WatchLink.NoServices -> link = WatchLink.NoServices
                else -> {
                    if (desk?.name != here.name) files.edit(here.id, here.name) {}
                    ask()
                }
            }
            draw()
        }
    }

    /** The catalog and the four slots. */
    private fun ask() {
        val to = node ?: return
        ask(to, RuleAsk(RuleLink.id(), RuleAct.catalog)) { r ->
            link = when (r?.status) {
                "ok" -> WatchLink.Ready
                "unsupported", "version" -> WatchLink.Outdated
                else -> WatchLink.Silent
            }
            if (r?.status == "ok") {
                send()
                if (slot >= 0) preview(0)
            }
            draw()
        }
    }

    /** Watches that are connected, that have the app, or that this phone holds drafts for. */
    private fun find(done: (List<StudioWatch>) -> Unit) {
        val held = files.all().associate { it.node to it.name }
        fun finish(connected: Map<String, String>, able: Map<String, String>, ok: Boolean) = done(
            (held + able + connected).map { (id, name) ->
                StudioWatch(id, name, when {
                    !ok -> WatchLink.NoServices
                    id !in connected -> WatchLink.Away
                    id in able -> WatchLink.Ready
                    else -> WatchLink.Outdated
                })
            }.sortedBy { it.name })
        runCatching {
            Wearable.getNodeClient(this).connectedNodes.addOnCompleteListener { t ->
                val connected = if (t.isSuccessful) t.result.associate { it.id to it.displayName } else emptyMap()
                Wearable.getCapabilityClient(this).getCapability(RuleLink.CAPABILITY, CapabilityClient.FILTER_ALL).addOnCompleteListener { a ->
                    finish(connected, if (a.isSuccessful) a.result.nodes.associate { it.id to it.displayName } else emptyMap(), t.isSuccessful)
                }
            }
        }.onFailure { finish(emptyMap(), emptyMap(), false) }
    }

    override fun chooseWatch() {
        find { list ->
            if (isFinishing || isDestroyed) return@find
            watches = list
            if (list.isEmpty()) return@find say("No watch is paired with this phone, or none has HookEcho yet.")
            val kit = StudioKit(this)
            kit.choose("Which watch?", list.map {
                Pick(it.name, when (it.link) {
                    WatchLink.Ready -> "Connected"
                    WatchLink.Away -> "Not connected"
                    WatchLink.Outdated -> "Connected. Needs a newer HookEcho"
                    else -> "Could not check"
                }, chosen = it.id == node)
            }) { i ->
                val w = list[i]
                node = w.id
                slot = -1
                live = ""
                RuleSync.select(this, w.id)
                files.edit(w.id, w.name) {}
                check()
            }
        }
    }

    override fun open(slot: Int) {
        this.slot = slot
        unfinished = false
        live = ""
        draw()
        preview(0)
    }

    override fun close() {
        if (slot < 0) return finish()
        slot = -1
        currentFocus?.let {
            getSystemService(android.view.inputmethod.InputMethodManager::class.java)?.hideSoftInputFromWindow(it.windowToken, 0)
            it.clearFocus()
        }
        previews.drop()
        asking = false
        unfinished = false
        back.isEnabled = false
        screen.draw(state())
    }

    private fun edit(change: (RuleDesk) -> Unit) {
        val to = node ?: return
        if (!files.edit(to, change = change)) say("This phone's storage is full. The change is not kept.")
    }

    override fun change(form: RuleForm, typing: Boolean) {
        val c = desk?.catalog ?: return
        // Putting the text back after a rotation is not an edit, and must not stop a waiting save.
        if (form == RuleForm.of(desk?.current(slot), c)) return
        val held = RuleForm.of(desk?.slots?.get(slot)?.seen?.rule, c)
        val rule = form.json(c)
        edit { d ->
            // Back to what the watch holds is no change at all, unless a save may be on its way.
            if (held == form && !d.conflict(slot) && d.slots[slot].draft?.sent.isNullOrEmpty()) d.slots[slot].draft = null
            else d.edit(slot, rule)
        }
        if (!typing) unfinished = false
        if (typing) screen.drawAround(state()) else screen.draw(state())
        preview(PAUSE)
    }

    override fun unfinished(yes: Boolean) {
        if (unfinished == yes) return
        unfinished = yes
        if (yes) { previews.drop(); asking = false }
        screen.drawAround(state())
    }

    private val later = Runnable { previewNow() }
    private fun preview(wait: Long) {
        // From here on an answer about the earlier draft is not this one's.
        previews.drop()
        asking = false
        timer.removeCallbacks(later)
        timer.postDelayed(later, wait)
    }

    private fun previewNow() {
        val to = node ?: return
        val d = desk ?: return
        if (slot < 0 || link != WatchLink.Ready || unfinished || d.slots[slot].draft?.let { it.rule == null } == true) return
        val rule = d.current(slot) ?: return
        val c = d.catalog ?: return
        val form = RuleForm.of(rule, c) ?: return
        if (form.problems(c).isNotEmpty()) return
        val at = slot
        val ask = previews.ask(at, rule)
        asking = true
        ask(to, ask) { r ->
            if (!previews.current(ask)) return@ask
            asking = false
            previewNote = when (r?.status) {
                "ok" -> ""
                "invalid" -> "The watch cannot use this combination."
                null -> "The watch did not answer. It will be asked again."
                else -> "Update HookEcho on both devices for previews."
            }
            r?.preview?.let { p -> live = rule; edit { it.preview(at, rule, p, now()) } } ?: run { live = "" }
            draw()
        }
    }

    override fun save() {
        val to = node ?: return
        var ok = false
        // Trying again keeps the same save, so the watch applies it once.
        edit { d ->
            if (d.slots[slot].draft == null && d.slots[slot].seen?.rule == null) d.edit(slot, d.current(slot))
            ok = d.status(slot) == RuleDesk.Status.Waiting || d.queue(slot, RuleLink.id(), now())
        }
        if (!ok) return draw()
        RuleSyncWorker.start(this, to, 20)
        draw()
        if (link == WatchLink.Ready) send() else check()
    }

    /** Every save waiting for this watch. A lost answer leaves them waiting; the worker goes on. */
    private fun send() {
        val to = node ?: return
        var asks = emptyList<RuleAsk>()
        edit { asks = it.asks(now()) }
        for (a in asks) ask(to, a) { r ->
            when (r?.status) {
                "saved" -> say("${RuleLink.name(a.slot)} saved on the watch")
                "conflict" -> if (desk?.conflict(a.slot) == true) say("${RuleLink.name(a.slot)} changed on the watch. Nothing was replaced.")
                null -> say("No confirmation yet. It will be sent again.")
            }
            if (desk?.waiting()?.isEmpty() == true) RuleSyncWorker.stop(this, to)
            // Another installation answered: read all of it.
            if (r?.store?.isNotEmpty() == true && desk?.slots?.any { it.store != r.store } == true) ask()
            draw()
        }
    }

    override fun hold() { edit { it.hold(slot) }; draw() }

    override fun discard() {
        edit { it.discard(slot) }
        redo()
    }

    override fun restore(rule: String) {
        val c = desk?.catalog ?: return
        if (RuleForm.of(rule, c) == null) return say("The watch no longer offers what that rule uses.")
        edit { it.restore(slot, rule) }
        redo()
    }

    /** The fields now show another rule. */
    private fun redo() {
        currentFocus?.clearFocus()
        unfinished = false
        previewNote = ""
        screen.draw(state())
        preview(0)
    }

    override fun reset() = confirm("Reset ${RuleLink.name(slot)}?",
        "The face will show Edit wherever this letter is used. You can restore the rule from here afterwards.", "Reset") {
        edit { it.edit(slot, null) }
        redo()
        save()
    }

    override fun duplicate() {
        val d = desk ?: return
        val rule = d.current(slot) ?: return
        val others = d.slots.indices.filter { it != slot }
        StudioKit(this).choose("Copy to", others.map { i ->
            Pick(RuleLink.name(i), when {
                d.slots[i].draft != null -> "Replaces its draft"
                d.slots[i].seen?.rule != null -> "As a draft. Its rule stays until you save"
                else -> "Not set"
            }, if (d.status(i) == RuleDesk.Status.Unreadable) "Holds a rule that is read only" else "")
        }) { n ->
            edit { it.edit(others[n], rule) }
            slot = others[n]
            say("Copied as a draft")
            redo()
        }
    }

    override fun useWatch() = discard()

    override fun replaceWatch() = confirm("Replace the watch's ${RuleLink.name(slot)}?",
        "Your draft takes the place of the rule shown here. If it has changed again, you will be asked again.", "Replace") {
        edit { it.replace(slot) }
        save()
    }

    private fun confirm(title: String, text: String, yes: String, run: () -> Unit) {
        AlertDialog.Builder(this).setTitle(title).setMessage(text)
            .setPositiveButton(yes) { _, _ -> run() }.setNegativeButton("Cancel", null).show()
    }

    private fun say(text: String) = Toast.makeText(this, text, Toast.LENGTH_LONG).show()

    companion object {
        private const val PAUSE = 500L
        private const val LIGHT_BARS = android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
            android.view.WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS

        /** The one way in, on Connected watch. */
        internal fun entry(host: Activity, body: LinearLayout) = body.addView(Button(host).apply {
            text = "Custom complications"
            isAllCaps = false
            setOnClickListener { host.startActivity(Intent(host, ComplicationStudio::class.java)) }
        }, LinearLayout.LayoutParams(-1, -2))
    }
}
