package io.hookecho.HookEcho

import io.hookecho.HookEcho.wear.compassName
import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.graphics.Color
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.widget.*
import com.google.android.gms.wearable.Node
import com.google.android.gms.wearable.Wearable
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** Launcher and Share panel. Incoming requests never change the active pane by themselves. */
internal class WatchPanel(private val host: Activity, private val body: LinearLayout) {
    private val prefs = RadarOffer.prefs(host)
    private val timer = Handler(Looper.getMainLooper())
    private var generation = 0
    private fun label(text: String) = TextView(host).also {
        it.text = text
        it.textSize = 16f
        it.gravity = Gravity.CENTER
        it.setTextColor(Color.rgb(177, 224, 244))
        it.setPadding(0, 16, 0, 16)
        body.addView(it)
    }
    private fun button(name: String, run: () -> Unit) {
        body.addView(Button(host).apply {
            text = name
            isAllCaps = false
            setOnClickListener { run() }
        })
    }
    private val status = label("Checking connection…")
    private fun time(epoch: Long) = DateTimeFormatter.ofPattern("MMM d yyyy h:mm a", Locale.US)
        .withZone(ZoneId.systemDefault()).format(Instant.ofEpochSecond(epoch))
        .replace(" AM"," am").replace(" PM"," pm")

    private fun RadarOffer.summary() = "$site · $product · " +
        (if (archive == 0L) "Live" else "Archive " + time(archive)) +
        "\n%.3f, %.3f".format(Locale.US, lat, lon)

    private fun outingDialog(duration: Int, daytimeOnly: Boolean = true) {
        val brief = TodayWidget.brief(host)
        val options = planOutings(brief.hourly, brief.issued, Instant.now().epochSecond, duration, 24, daytimeOnly)
        val message = buildString {
            appendLine(brief.title)
            appendLine(brief.footer)
            appendLine(if (daytimeOnly) "7 am–9 pm local" else "All hours")
            if (options.isEmpty()) appendLine("No complete upcoming interval. Refresh the forecast on your watch.")
            else {
                appendLine("Next 24 h · ranked by lowest peak hourly precipitation chance. Check warnings separately.")
                for (slot in options) {
                    appendLine()
                    appendLine(time(slot.start) + " · $duration h")
                    appendLine("Hourly  " + slot.chances.joinToString("  ") { "$it%" })
                }
            }
        }
        AlertDialog.Builder(host).setTitle("Outing planner · $duration h")
            .setMessage(message)
            .setNeutralButton("Duration") { _, _ ->
                AlertDialog.Builder(host).setTitle("Duration")
                    .setItems(arrayOf("1 hour", "2 hours", "3 hours", "4 hours")) { _, i -> outingDialog(i + 1, daytimeOnly) }
                    .show()
            }
            .setNegativeButton(if (daytimeOnly) "All hours" else "7 am–9 pm") { _, _ ->
                outingDialog(duration, !daytimeOnly)
            }
            .setPositiveButton("Close", null).show()
    }

    fun refresh() {
        body.removeAllViews()
        body.addView(status)
        status.text = "Checking connection…"
        val outgoing = RadarOffer.parse(prefs.getString("outgoing", null))
        val previous = RadarOffer.parse(prefs.getString("previous", null))
        val incoming = RadarOffer.parse(prefs.getString("incoming", null))
        button("Refresh connection") { refresh() }
        val brief = TodayWidget.brief(host)
        if (brief.title.startsWith("Today ·")) label(listOf(brief.title, brief.main, brief.detail, brief.footer).joinToString("\n"))
        if (brief.hourly.isNotEmpty()) button("Plan an outing · next 24 h") { outingDialog(2) }
        if (incoming != null) {
            label("From watch · " + incoming.summary() + (incoming.gauge?.let { "\nNWPS gauge · $it" } ?: ""))
            incoming.storm?.let { cell ->
                val motion = cell.towardDeg?.let { "Toward ${compassName(it)} · ${cell.speedKt} kt" }
                label("NST cell ${cell.id} · scan position\n" + (motion ?: "Motion unavailable"))
                button("Live radar at scan location") {
                    open(incoming.copy(storm = null, archive = 0), "REF")
                }
                if (cell.track.isNotEmpty()) {
                    label("Estimated positions from this scan · motion may change. Open live radar at a location.")
                    for (point in cell.track) {
                        val valid = incoming.archive + point.minutes * 60L
                        button("+${point.minutes} min · ${time(valid)}\n" +
                            "%.3f, %.3f".format(Locale.US, point.lat, point.lon)) {
                            open(incoming.copy(storm = null, archive = 0, lat = point.lat, lon = point.lon), "REF")
                        }
                    }
                }
            }
            val match = incoming.product in RadarOffer.moments
            button(if (incoming.gauge != null) "Open gauge on phone" else if (incoming.storm != null) "Request scan time · Level II" else if (match) "Open on phone · Level II" else "Open location only") {
                open(incoming, incoming.product)
            }
        }
        if (outgoing != null) {
            label("Last phone view · " + time(outgoing.sent / 1000) + "\n" + outgoing.summary())
            button("Send radar view to watch") { connect(outgoing) }
        } else label("Enable watch relay and open phone radar to share a recent view.")
        if (incoming != null) button("Dismiss watch offer") {
            if (RadarOffer.parse(prefs.getString("incoming", null)) == incoming)
                prefs.edit().remove("incoming").apply()
            refresh()
        }
        if (previous != null) button("Return to ${previous.site} · ${previous.product}") {
            open(previous, previous.product)
        }
        val target = incoming ?: outgoing
        if (target != null) {
            label("Quick products · " + target.site + if (incoming != null) " · watch" else " · phone")
            val selected = prefs.getString("tools", "REF,VEL,CC,ZDR,KDP,SW")!!.split(",")
            selected.chunked(3).forEach { row ->
                val strip = LinearLayout(host)
                for (code in row) strip.addView(Button(host).apply {
                    text = code
                    setOnClickListener { open(target, code) }
                }, LinearLayout.LayoutParams(0, -2, 1f))
                body.addView(strip)
            }
            button("Choose quick products") {
                val all = RadarOffer.moments.toTypedArray()
                val checked = BooleanArray(all.size) { all[it] in selected }
                AlertDialog.Builder(host).setTitle("Choose up to six products")
                    .setMultiChoiceItems(all, checked) { _, _, _ -> }
                    .setPositiveButton("Save") { _, _ ->
                        val chosen = all.filterIndexed { i, _ -> checked[i] }
                        if (chosen.size in 1..6) {
                            prefs.edit().putString("tools", chosen.joinToString(",")).apply()
                            refresh()
                        } else Toast.makeText(host, "Choose one to six products", Toast.LENGTH_SHORT).show()
                    }.setNegativeButton("Cancel", null).show()
            }
        }
        connect(null)
    }

    private fun open(view: RadarOffer, product: String) {
        if (RadarOffer.parse(view.json()) == null) return refresh()
        val note = if (product in RadarOffer.moments) "Request $product · Level II. Tilt indices may differ."
            else "Keep the phone product. $product is unavailable in this link."
        AlertDialog.Builder(host).setTitle("Change active radar view?")
            .setMessage(view.summary() + "\n" + note)
            .setPositiveButton("Open") { _, _ ->
                if (RadarOffer.parse(view.json()) == null) refresh()
                else {
                    val captured = RadarOffer.parse(prefs.getString("outgoing", null))
                    if (captured != null) prefs.edit().putString("previous", captured.json()).apply()
                    host.startActivity(Intent(host, MainActivity::class.java)
                        .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                        .putExtra(MainActivity.EXTRA_GOTO, view.link(product)))
                }
            }.setNegativeButton("Cancel", null).show()
    }

    private fun connect(offer: RadarOffer?) {
        val id = ++generation
        timer.postDelayed({
            if (id == generation) {
                generation++
                status.text = "No reply · check pairing and watch app version"
            }
        }, 12000)
        fun finish(text: String) {
            if (generation != id) return
            generation++
            status.text = text
        }
        fun request(node: Node) {
            if (generation != id) return
            if (offer != null && RadarOffer.parse(offer.json()) == null) return finish("View expired · refresh")
            val path = if (offer == null) RadarOffer.STATUS else RadarOffer.PATH
            val bytes = offer?.json()?.toByteArray() ?: byteArrayOf()
            Wearable.getMessageClient(host).sendRequest(node.id, path, bytes).addOnCompleteListener { task ->
                val response = if (task.isSuccessful) task.result.decodeToString().take(512) else "unsupported"
                val message = when {
                    response == "ready" -> "Review in watch map → Phone view"
                    response == "unsupported" -> "Update HookEcho on watch"
                    offer != null -> "View declined · refresh and retry"
                    else -> response
                }
                finish(node.displayName + "\n" + message)
            }
        }
        runCatching {
            Wearable.getNodeClient(host).connectedNodes.addOnCompleteListener { task ->
                if (id != generation) return@addOnCompleteListener
                val nodes = if (task.isSuccessful) task.result else emptyList()
                when {
                    nodes.isEmpty() -> finish("No connected watch")
                    nodes.size == 1 -> request(nodes.first())
                    else -> AlertDialog.Builder(host).setTitle("Select watch")
                        .setItems(nodes.map { it.displayName }.toTypedArray()) { _, i -> request(nodes[i]) }
                        .setOnCancelListener { finish("No watch selected") }.show()
                }
            }
        }.onFailure { finish("Watch services unavailable") }
    }

    fun stop() {
        generation++
        timer.removeCallbacksAndMessages(null)
    }
}
