package io.hookecho.HookEcho

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.widget.*
import com.google.android.gms.wearable.Node
import com.google.android.gms.wearable.Wearable
import java.time.Instant
import java.util.Locale

/** Launcher and Share panel. Incoming requests never change the active pane by themselves. */
internal class WatchPanel(private val host: Activity, private val body: LinearLayout) {
    private val prefs = RadarOffer.prefs(host)
    private val timer = Handler(Looper.getMainLooper())
    private var generation = 0
    private val cards = WatchCards(host, body)
    private var name = "Your watch"
    private fun time(epoch: Long) = watchTime(epoch)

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
        val incoming = RadarOffer.parse(prefs.getString("incoming", null))
        val products = prefs.getString("tools", "REF,VEL,CC,ZDR,KDP,SW")!!.split(",")
        cards.draw(
            WatchView(
                incoming = incoming,
                outgoing = RadarOffer.parse(prefs.getString("outgoing", null)),
                previous = RadarOffer.parse(prefs.getString("previous", null)),
                brief = TodayWidget.brief(host),
                forecast = ForecastWorker.Config.load(host),
                forecastAt = ForecastWorker.lastRead(host),
                products = products,
            ),
            object : WatchActions {
                override fun check() = refresh()
                override fun open(view: RadarOffer, product: String) = this@WatchPanel.open(view, product)
                override fun send(view: RadarOffer) = connect(view)
                override fun dismissOffer() {
                    if (RadarOffer.parse(prefs.getString("incoming", null)) == incoming)
                        prefs.edit().remove("incoming").apply()
                    refresh()
                }
                override fun chooseProducts() = productsDialog(products)
                override fun planOuting() = outingDialog(2)
                override fun readForecast() {
                    ForecastWorker.runNow(host)
                    // Queued, not done: the time above changes once one has really been read.
                    Toast.makeText(host, "Asked for one. It is read when the phone is online.", Toast.LENGTH_LONG).show()
                }
            },
        )
        connect(null)
    }

    private fun productsDialog(selected: List<String>) {
        val all = RadarOffer.moments.toTypedArray()
        val checked = BooleanArray(all.size) { all[it] in selected }
        AlertDialog.Builder(host).setTitle("Choose up to six products")
            .setMultiChoiceItems(all, checked) { _, i, on -> checked[i] = on }
            .setPositiveButton("Save") { _, _ ->
                val chosen = all.filterIndexed { i, _ -> checked[i] }
                if (chosen.size in 1..6) {
                    prefs.edit().putString("tools", chosen.joinToString(",")).apply()
                    refresh()
                } else Toast.makeText(host, "Choose one to six products", Toast.LENGTH_SHORT).show()
            }.setNegativeButton("Cancel", null).show()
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
        cards.link(LinkState.Checking, name, if (offer == null) "Checking the connection…" else "Sending the radar view…")
        timer.postDelayed({
            if (id == generation) {
                generation++
                cards.link(LinkState.Trouble, name, "No reply. Check pairing and the watch app's version.")
            }
        }, 12000)
        fun finish(text: String, state: LinkState = LinkState.Trouble) {
            if (generation != id) return
            generation++
            cards.link(state, name, text)
        }
        fun request(node: Node) {
            if (generation != id) return
            name = node.displayName
            if (offer != null && RadarOffer.parse(offer.json()) == null) return finish("That view has expired. Open the radar again to share a new one.")
            val path = if (offer == null) RadarOffer.STATUS else RadarOffer.PATH
            val bytes = offer?.json()?.toByteArray() ?: byteArrayOf()
            Wearable.getMessageClient(host).sendRequest(node.id, path, bytes).addOnCompleteListener { task ->
                val response = if (task.isSuccessful) task.result.decodeToString().take(512) else "unsupported"
                val message = when {
                    response == "ready" -> if (offer == null) "Connected and ready" else "Sent. Review it on the watch: map, then Phone view."
                    response == "unsupported" -> "Update HookEcho on the watch"
                    offer != null -> "The watch declined it. Check again and retry."
                    else -> response
                }
                // Any text but the two known refusals is the watch answering for itself.
                val good = response == "ready" || offer == null && response != "unsupported"
                finish(message, if (good) LinkState.Ready else LinkState.Trouble)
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
