package io.hookecho.HookEcho

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.graphics.Typeface
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

/**
 * Delivery health for background alerts: what was last verified, what carries the checks now, and
 * what the phone is blocking.
 *
 * Opened by tapping the watch's own notification, and from Android's notification settings for
 * HookEcho ("Additional settings in the app", the NOTIFICATION_PREFERENCES filter). Both work when
 * the app itself will not start, which is one of the times it is needed.
 */
class AlertHealthActivity : Activity() {
    private val handler = Handler(Looper.getMainLooper())
    private lateinit var body: LinearLayout
    private var shown: List<Pair<String, String>> = emptyList()
    private var fixes: List<String> = emptyList()
    @Volatile private var checking = false

    private val tick = object : Runnable {
        override fun run() {
            render()
            handler.postDelayed(this, 5_000)
        }
    }

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        title = "Alert delivery"
        AlertService.createChannels(this)
        val pad = dp(16)
        body = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
        }
        setContentView(ScrollView(this).apply {
            fitsSystemWindows = true
            addView(body)
        })
    }

    override fun onResume() {
        super.onResume()
        handler.post(tick)
    }

    override fun onPause() {
        handler.removeCallbacks(tick)
        super.onPause()
    }

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()

    private fun render() {
        val now = AlertPoll.now(this)
        val next = DeliveryText.sections(AlertPoll.health(this), now)
        val wanted = if (now.enabled) wantedFixes(now.access) else emptyList()
        // Rebuilding under a screen reader or a finger loses the focus, so only when it changed.
        if (next == shown && wanted == fixes && body.childCount > 0) return
        shown = next
        fixes = wanted
        body.removeAllViews()
        for ((heading, text) in next) {
            body.addView(TextView(this).apply {
                this.text = heading
                textSize = 18f
                typeface = Typeface.DEFAULT_BOLD
                isAccessibilityHeading = true
                setPadding(0, dp(12), 0, dp(4))
            })
            body.addView(TextView(this).apply {
                this.text = text
                textSize = 16f
                setTextIsSelectable(true)
            })
            if (heading == "Needs attention") for (f in wanted) body.addView(button(f) { fix(f) })
        }
        body.addView(button("Check now") { v -> check(v as Button) })
    }

    private fun button(label: String, onClick: (View) -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        minHeight = dp(48)
        setOnClickListener(onClick)
    }

    private fun wantedFixes(a: DeliveryAccess) = buildList {
        if (!a.notifications || a.blockedChannels.isNotEmpty()) add(NOTIFICATIONS)
        if (!a.exactAlarms) add(EXACT)
        if (!a.batteryExempt || a.backgroundRestricted) add(BATTERY)
        if (a.dataSaver) add(DATA)
    }

    private fun fix(what: String) {
        val app = Uri.parse("package:$packageName")
        when (what) {
            NOTIFICATIONS -> {
                if (Build.VERSION.SDK_INT >= 33 &&
                    shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS)
                ) requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
                else open(
                    Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                        .putExtra(Settings.EXTRA_APP_PACKAGE, packageName)
                )
            }
            EXACT -> AlertAlarm.requestExact(this)
            BATTERY -> if (AlertAlarm.isExempt(this)) {
                open(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, app))
            } else AlertAlarm.requestExemption(this)
            DATA -> open(Intent(Settings.ACTION_IGNORE_BACKGROUND_DATA_RESTRICTIONS_SETTINGS, app))
        }
    }

    private fun open(i: Intent) {
        runCatching { startActivity(i) }
    }

    private fun check(b: Button) {
        if (checking) return
        checking = true
        b.isEnabled = false
        b.text = "Checking…"
        val app = applicationContext
        Thread {
            runCatching { AlertPoll.run(app, Scheduler.MANUAL) }
            checking = false
            handler.post {
                shown = emptyList()
                render()
            }
        }.start()
    }

    private companion object {
        const val NOTIFICATIONS = "Allow notifications"
        const val EXACT = "Allow exact alarms"
        const val BATTERY = "Change battery setting"
        const val DATA = "Allow background data"
    }
}
