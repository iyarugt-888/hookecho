package io.hookecho.HookEcho

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.widget.LinearLayout
import android.widget.TextView
import io.hookecho.HookEcho.wear.compassName
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** The colours of the phone's native watch screen: the watch app's own roles, on the phone. */
internal object WatchInk {
    val base = Color.rgb(11, 14, 19)
    val card = Color.rgb(18, 24, 33)
    val raised = Color.rgb(31, 41, 55)
    val text = Color.rgb(241, 239, 232)
    val quiet = Color.rgb(167, 178, 195)
    val accent = Color.rgb(125, 211, 240)
    val good = Color.rgb(98, 217, 154)
    val caution = Color.rgb(255, 150, 69)
}

/** What the watch link is known to be. Only an answer from a watch makes it [Ready]. */
internal enum class LinkState(val color: Int) {
    Checking(WatchInk.quiet), Ready(WatchInk.good), Trouble(WatchInk.caution)
}

/** All the screen shows, read from what the phone has stored; nothing here is guessed. */
internal data class WatchView(
    val incoming: RadarOffer? = null,
    val outgoing: RadarOffer? = null,
    val previous: RadarOffer? = null,
    val brief: Brief,
    val forecast: ForecastWorker.Config = ForecastWorker.Config(),
    /** When the background forecast on file was read, in epoch seconds; null when there is none. */
    val forecastAt: Long? = null,
    val products: List<String> = emptyList(),
)

internal interface WatchActions {
    fun check() {}
    fun open(view: RadarOffer, product: String) {}
    fun send(view: RadarOffer) {}
    fun dismissOffer() {}
    fun chooseProducts() {}
    fun planOuting() {}
    fun readForecast() {}
}

/** "Oct 4 2026 4:30 pm" in the phone's zone. */
internal fun watchTime(epoch: Long, zone: ZoneId = ZoneId.systemDefault()): String =
    DateTimeFormatter.ofPattern("MMM d yyyy h:mm a", Locale.US).withZone(zone).format(Instant.ofEpochSecond(epoch))
        .replace(" AM", " am").replace(" PM", " pm")

/** What the background forecast is set to do, in words. */
internal fun forecastSchedule(c: ForecastWorker.Config): String = when (c.hours) {
    0 -> "Off. Turn it on in the watch's Watch tiles or in this app's Preferences."
    1 -> "Every hour, for " + (if (c.watchPosition() != null) "the watch's place" else "this phone's last position")
    else -> "Every ${c.hours} hours, for " + (if (c.watchPosition() != null) "the watch's place" else "this phone's last position")
}

/**
 * The connected watch, in cards: the link, what the watch sent, the radar view to share, and what
 * the phone reads for it in the background. [WatchPanel] does the work; this only draws.
 */
internal class WatchCards(private val context: Context, private val body: LinearLayout) {
    private lateinit var linkName: TextView
    private lateinit var linkText: TextView
    private fun dp(n: Int) = (n * context.resources.displayMetrics.density).toInt()

    private fun LinearLayout.line(text: String, size: Float = 15f, color: Int = WatchInk.quiet, bold: Boolean = false, top: Int = 4) =
        TextView(context).also {
            it.text = text
            it.textSize = size
            it.setTextColor(color)
            if (bold) it.setTypeface(Typeface.DEFAULT, Typeface.BOLD)
            it.setLineSpacing(0f, 1.1f)
            addView(it, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { topMargin = dp(top) })
        }

    private fun card(title: String?, draw: LinearLayout.() -> Unit) {
        val card = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            background = GradientDrawable().apply { setColor(WatchInk.card); cornerRadius = dp(18).toFloat() }
            setPadding(dp(18), dp(14), dp(18), dp(16))
        }
        if (title != null) card.line(title, 18f, WatchInk.text, bold = true, top = 0).also {
            if (android.os.Build.VERSION.SDK_INT >= 28) it.isAccessibilityHeading = true
        }
        card.draw()
        body.addView(card, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(12) })
    }

    /** A 48 dp row a finger can hit; [main] for the one action a card is for. */
    private fun LinearLayout.action(name: String, main: Boolean = false, weight: Float = 0f, run: () -> Unit) {
        val button = TextView(context).apply {
            text = name
            textSize = 15f
            gravity = Gravity.CENTER
            minHeight = dp(48)
            setPadding(dp(12), dp(8), dp(12), dp(8))
            setTextColor(if (main) WatchInk.base else WatchInk.text)
            setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL))
            val shape = GradientDrawable().apply { setColor(if (main) WatchInk.accent else WatchInk.raised); cornerRadius = dp(14).toFloat() }
            background = RippleDrawable(ColorStateList.valueOf(Color.argb(60, 255, 255, 255)), shape, null)
            isClickable = true
            isFocusable = true
            accessibilityDelegate = object : View.AccessibilityDelegate() {
                override fun onInitializeAccessibilityNodeInfo(host: View, info: android.view.accessibility.AccessibilityNodeInfo) {
                    super.onInitializeAccessibilityNodeInfo(host, info)
                    info.className = "android.widget.Button"
                }
            }
            setOnClickListener { run() }
        }
        addView(button, LinearLayout.LayoutParams(if (weight > 0) 0 else MATCH_PARENT, WRAP_CONTENT, weight).apply {
            if (weight > 0) { if (childCount > 0) leftMargin = dp(8) } else topMargin = dp(10)
        })
    }

    private fun LinearLayout.strip(draw: LinearLayout.() -> Unit) = addView(
        LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL; draw() },
        LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { topMargin = dp(10) },
    )

    private fun RadarOffer.summary() = "$site · $product · " + (if (archive == 0L) "Live" else "Archive " + watchTime(archive)) +
        "\n%.3f, %.3f".format(Locale.US, lat, lon)

    fun link(state: LinkState, name: String, text: String) {
        linkName.text = "●  $name"
        linkName.setTextColor(state.color)
        linkText.text = text
        linkText.announceForAccessibility("$name. $text")
    }

    fun draw(v: WatchView, go: WatchActions) {
        body.removeAllViews()
        card(null) {
            linkName = line("", 18f, WatchInk.quiet, bold = true, top = 0)
            linkText = line("")
            v.outgoing?.let { line("Last radar view shared " + watchTime(it.sent / 1000), 13f) }
            action("Check again") { go.check() }
        }
        v.incoming?.let { offer(it, go) }
        val target = v.incoming ?: v.outgoing
        card("Radar view") {
            if (v.outgoing != null) {
                line(v.outgoing.summary(), color = WatchInk.text)
                action("Send to watch", main = v.incoming == null) { go.send(v.outgoing) }
            } else line("Nothing recent to send. Turn on the watch relay and open the radar on this phone.")
            v.previous?.let { p -> action("Return to ${p.site} · ${p.product}") { go.open(p, p.product) } }
            if (target != null) {
                line("Quick products for ${target.site}" + if (v.incoming != null) ", from the watch" else "", 13f, top = 14)
                for (row in v.products.chunked(3)) strip {
                    for (code in row) action(code, weight = 1f) { go.open(target, code) }
                }
                action("Choose quick products") { go.chooseProducts() }
            }
        }
        card("In the background") {
            line("HRRR forecast", color = WatchInk.text)
            line(forecastSchedule(v.forecast), top = 1)
            line(v.forecastAt?.let { "Last read " + watchTime(it) } ?: "None read yet", 13f, top = 1)
            // The phone can only read one for a place it knows.
            action("Read one now") { go.readForecast() }
            line(v.brief.title.removePrefix("HookEcho · "), color = WatchInk.text, top = 16)
            for (text in listOf(v.brief.main, v.brief.detail)) if (text.isNotEmpty()) line(text, top = 1)
            if (v.brief.title.startsWith("Today ·")) line(v.brief.footer, 13f, top = 1)
            if (v.brief.hourly.isNotEmpty()) action("Plan an outing in the next 24 h") { go.planOuting() }
        }
        card("If the watch does not answer") {
            line("Keep both devices near each other with Bluetooth on.")
            line("Open HookEcho once on the watch.")
            line("Install the same HookEcho version on both.")
        }
    }

    private fun offer(incoming: RadarOffer, go: WatchActions) = card("From the watch") {
        line(incoming.summary() + (incoming.gauge?.let { "\nNWPS gauge · $it" } ?: ""), color = WatchInk.text)
        val match = incoming.product in RadarOffer.moments
        action(
            if (incoming.gauge != null) "Open gauge on phone" else if (incoming.storm != null) "Request scan time · Level II"
            else if (match) "Open on phone · Level II" else "Open location only",
            main = true,
        ) { go.open(incoming, incoming.product) }
        incoming.storm?.let { cell ->
            val motion = cell.towardDeg?.let { "Toward ${compassName(it)} · ${cell.speedKt} kt" }
            line("NST cell ${cell.id} · scan position\n" + (motion ?: "Motion unavailable"), top = 14)
            action("Live radar at scan location") { go.open(incoming.copy(storm = null, archive = 0), "REF") }
            if (cell.track.isNotEmpty()) {
                line("Estimated positions from this scan. Motion may change. Open live radar at one:", 13f, top = 14)
                for (point in cell.track) action(
                    "+${point.minutes} min · ${watchTime(incoming.archive + point.minutes * 60L)}\n" +
                        "%.3f, %.3f".format(Locale.US, point.lat, point.lon),
                ) { go.open(incoming.copy(storm = null, archive = 0, lat = point.lat, lon = point.lon), "REF") }
            }
        }
        action("Dismiss") { go.dismissOffer() }
    }
}
