package io.hookecho.HookEcho

import android.app.Activity
import android.app.AlertDialog
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.Typeface
import android.content.res.ColorStateList
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.widget.*
import com.google.android.gms.wearable.Node
import com.google.android.gms.wearable.Wearable

/** Also available from the launcher shortcut. Opening the screen never sends a request. */
class FacePicker : Activity() {
    private lateinit var panel: WatchPanel
    private val timer = Handler(Looper.getMainLooper())
    private var generation = 0
    private lateinit var scroll: ScrollView
    private lateinit var status: TextView
    private val buttons = mutableListOf<Button>()
    private fun dp(n: Int) = (n * resources.displayMetrics.density).toInt()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val body = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setPadding(dp(16), dp(28), dp(16), dp(24))
        }
        fun label(value: String, size: Float) = TextView(this).apply {
            text = value
            textSize = size
            gravity = Gravity.CENTER
            setPadding(0, dp(6), 0, dp(6))
            body.addView(this)
        }
        label("Connected watch", 28f).apply {
            setTypeface(null, Typeface.BOLD)
            gravity = Gravity.START
            setTextColor(WatchInk.text)
            layoutParams = LinearLayout.LayoutParams(-1, -2).apply { leftMargin = dp(2); bottomMargin = dp(8) }
        }
        val container = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
        }
        body.addView(container, LinearLayout.LayoutParams(-1, -2))
        panel = WatchPanel(this, container)
        ComplicationStudio.entry(this, body)
        label("Watch faces", 21f).setTypeface(null, Typeface.BOLD)
        status = label("Choose a face, then approve setup on your watch. Requires HookEcho on Wear OS 5 or newer.", 16f)
        for (face in FaceCatalog.values()) {
            val accent = Color.parseColor(if (face == FaceCatalog.TABICO) "#FFC2A6" else "#88DAFF")
            val preview = ImageView(this).apply {
                setImageBitmap(assets.open(face.key + ".png").use { BitmapFactory.decodeStream(it) })
                contentDescription = face.title + " preview"
            }
            body.addView(preview, LinearLayout.LayoutParams(dp(162), dp(162)).apply {
                topMargin = dp(22)
            })
            label(face.detail, 15f)
            buttons += Button(this).apply {
                backgroundTintList = ColorStateList.valueOf(accent)
                setTextColor(Color.BLACK)
                isAllCaps = false
                text = "Send " + face.title + " to watch"
                setOnClickListener { findWatch(face) }
                body.addView(this)
            }
        }
        body.addView(Button(this).apply {
            text = "Done"
            setOnClickListener { finish() }
        })
        scroll = ScrollView(this).apply {
            setBackgroundColor(WatchInk.base)
            addView(body)
            if (android.os.Build.VERSION.SDK_INT >= 30) setOnApplyWindowInsetsListener { view, insets ->
                val bars = insets.getInsets(android.view.WindowInsets.Type.systemBars())
                view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
                insets
            }
        }
        setContentView(scroll)
    }

    private fun show(message: String, busy: Boolean = false) {
        status.text = message
        status.announceForAccessibility(message)
        scroll.smoothScrollTo(0, 0)
        buttons.forEach { it.isEnabled = !busy }
        val id = ++generation
        if (busy) timer.postDelayed({
            if (generation == id) show("No reply. Check the watch for a prompt or update HookEcho on the watch.")
        }, 15000)
    }

    override fun onResume() {
        super.onResume()
        panel.refresh()
    }

    override fun onStop() {
        panel.stop()
        super.onStop()
    }

    override fun onDestroy() {
        generation++
        timer.removeCallbacksAndMessages(null)
        super.onDestroy()
    }

    private fun findWatch(face: FaceCatalog) {
        show("Finding connected watches…", true)
        val id = generation
        Wearable.getNodeClient(this).connectedNodes.addOnCompleteListener { task ->
            if (generation != id) return@addOnCompleteListener
            val nodes = if (task.isSuccessful) task.result else emptyList()
            when (nodes.size) {
                0 -> show("No watch connected. Reconnect it or use Watch faces in HookEcho settings on the watch.")
                1 -> send(nodes.first(), face)
                else -> {
                    show("Choose a watch for " + face.title)
                    AlertDialog.Builder(this).setTitle("Choose watch")
                        .setItems(nodes.map { it.displayName }.toTypedArray()) { _, index -> send(nodes[index], face) }
                        .show()
                }
            }
        }
    }

    private fun send(node: Node, face: FaceCatalog) {
        show("Contacting " + node.displayName + "…", true)
        val id = generation
        Wearable.getMessageClient(this).sendRequest(node.id, FaceCatalog.PATH, face.key.toByteArray())
            .addOnCompleteListener { task ->
                if (generation != id) return@addOnCompleteListener
                show(when (if (task.isSuccessful) task.result.decodeToString() else "") {
                    "offered" -> "Open the " + face.title + " notification on " + node.displayName + " to continue."
                    "blocked" -> "Watch notifications are off. Open HookEcho → Settings → Watch faces on the watch."
                    "old" -> "This watch needs Wear OS 5 or newer."
                    else -> "No setup confirmation. Check the connection and update HookEcho on the watch."
                })
            }
    }
}
