package io.hookecho.HookEcho.wear

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import com.google.android.gms.wearable.DataEvent
import com.google.android.gms.wearable.DataEventBuffer
import com.google.android.gms.wearable.DataMapItem
import com.google.android.gms.wearable.MessageEvent
import com.google.android.gms.wearable.WearableListenerService
import java.time.Duration
import java.time.Instant

/**
 * Receives the phone's detections (`WatchRelay.kt` on the phone) whenever they change, even with
 * the watch app closed: stores them ([Relay.accept]), redraws the tile and complication, and
 * buzzes for a tornado near "me" ([RelayAlarm]).
 */
class RelayListener : WearableListenerService() {
    override fun onRequest(node: String, path: String, data: ByteArray): com.google.android.gms.tasks.Task<ByteArray> {
        if (path == io.hookecho.HookEcho.RuleLink.REQUEST) {
            val app = applicationContext
            return com.google.android.gms.tasks.Tasks.call(rules) { RuleStore.answer(app, data) }
        }
        val reply = when (path) {
            io.hookecho.HookEcho.RadarOffer.PATH -> io.hookecho.HookEcho.RadarOffer.receive(this, node, data)
            io.hookecho.HookEcho.RadarOffer.STATUS -> watchStatus(this, node)
            io.hookecho.HookEcho.FaceCatalog.PATH -> offerFace(this, data)
            else -> "unsupported"
        }
        return com.google.android.gms.tasks.Tasks.forResult(reply.toByteArray())
    }

    override fun onDataChanged(events: DataEventBuffer) {
        for (e in events) {
            if (e.type != DataEvent.TYPE_CHANGED) continue
            val path = e.dataItem.uri.path
            if(path?.startsWith(io.hookecho.HookEcho.DailyConfig.SNAPSHOT)==true){ TodayStore.background(applicationContext,e.dataItem); continue }
            if (path?.startsWith(io.hookecho.HookEcho.PointLink.ASSET) == true) {
                PointClient.asset(applicationContext, e.dataItem)
                continue
            }
            if (path == UpdateProtocol.PATH_UPDATE || path == UpdateProtocol.PATH_BUILD_INFO) {
                val m = DataMapItem.fromDataItem(e.dataItem).dataMap
                val body = m.getString("json") ?: continue
                // Our own build-info comes back here too; only the phone's matters.
                if (path == UpdateProtocol.PATH_UPDATE) WatchUpdater.onAnnouncement(applicationContext, body)
                else if (m.getString("side") == "phone") WatchUpdater.onPhoneBuild(applicationContext, body)
                continue
            }
            if (path == PhoneData.PATH_CELLS || path == PhoneData.PATH_FORECAST || path == PhoneData.PATH_BACKGROUND) {
                val m = DataMapItem.fromDataItem(e.dataItem).dataMap
                val body = m.getString("json") ?: continue
                val at = m.getLong("sent").takeIf { it > 0 }?.let(Instant::ofEpochMilli) ?: continue
                val kept = PhoneData.accept(applicationContext, path, body, minOf(at, Instant.now()))
                if (kept && path == PhoneData.PATH_CELLS) NearestStormComplication.refresh(applicationContext)
                // A new background forecast: redraw the forecast tile.
                if (kept && path == PhoneData.PATH_BACKGROUND) runCatching { ForecastTile.refresh(applicationContext) }
                continue
            }
            if (path != PATH) continue
            val map = DataMapItem.fromDataItem(e.dataItem).dataMap
            val json = map.getString("json") ?: continue
            // When the phone sent it, not when it arrived: a relay held while the watch was out
            // of reach is as old as it is, not new.
            val sent = map.getLong("sent").takeIf { it > 0 }?.let(Instant::ofEpochMilli) ?: continue
            val r = Relay.accept(applicationContext, json, minOf(sent, Instant.now())) ?: continue
            runCatching { RelayAlarm.check(applicationContext, r) }
            // Something serious: rebuild the tile's snapshot so its line names it; otherwise
            // just redraw.
            if (r.marks.any { RelayAlarm.rank(it) > 0 }) RefreshWorker.runNow(applicationContext)
            else RefreshWorker.notifySurfaces(applicationContext)
        }
    }

    /** "check" or "retry" from the phone's Software updates settings. */
    override fun onMessageReceived(event: MessageEvent) {
        if (event.path == io.hookecho.HookEcho.PointLink.RESPONSE) return PointClient.receive(event)
        if (event.path != UpdateProtocol.PATH_COMMAND) return
        val cmd = String(event.data, Charsets.UTF_8)
        if (cmd == "check" || cmd == "retry") WatchUpdater.onCommand(applicationContext, cmd)
    }

    companion object {
        const val PATH = "/hookecho/detections"
        /** One at a time, in order, off the thread the other messages arrive on. */
        private val rules = java.util.concurrent.Executors.newSingleThreadExecutor()
    }
}

/**
 * The buzz for a relayed tornado near "me": a tornado ID verdict of "likely" or stronger, or a
 * debris signature, within [NEAR_KM]. Only for someone who turned it on. Once an episode, not once a
 * volume: it buzzes again only for something more serious than the last buzz, or after [QUIET] with
 * none. It has its own channel, below the one for NWS warnings, and neither reads nor changes theirs.
 */
object RelayAlarm {
    const val NEAR_KM = 40.0
    val QUIET: Duration = Duration.ofMinutes(30)
    /** Past this a storm has moved too far from its scan to buzz about. */
    val OLDEST_SCAN: Duration = Relay.STALE
    private const val CHANNEL = "experimental_detections"
    /** Made at the importance and category of an NWS warning. A channel cannot be toned down once made. */
    private const val OLD_CHANNEL = "phone_detections"
    private const val PREFS = "relay_alarm"
    internal const val ID = 0x7E1A

    /** How serious a mark is for the buzz: 0 not at all, then debris 3, likely 3, debris tier 4, confirmed 5. */
    fun rank(m: RelayMark): Int = when (m.kind) {
        RelayKind.Tornado -> if (m.tier >= 1) m.tier + 2 else 0
        RelayKind.Debris -> 3
        RelayKind.Couplet -> 0
    }

    /** The mark to buzz for now, or null: the most serious one near [home] that clears the rules. */
    fun due(r: Relayed, home: DoubleArray, lastRank: Int, lastAt: Instant?, now: Instant): RelayMark? {
        if (r.volumeTime == null || !r.fresh(now) || Duration.between(r.volumeTime, now) > OLDEST_SCAN) return null
        val m = r.marks.filter { rank(it) > 0 && MapMath.km(home[0], home[1], it.lat, it.lon) <= NEAR_KM }
            .maxByOrNull { rank(it) } ?: return null
        val quiet = lastAt == null || Duration.between(lastAt, now) >= QUIET
        return m.takeIf { quiet || rank(it) > lastRank }
    }

    /**
     * The notification's title and text: whose radar and which scan, how old it was when sent, and
     * that it is a guess. [official] is the NWS warning in force at "me", which comes first.
     */
    fun words(r: Relayed, m: RelayMark, home: DoubleArray, official: String?, now: Instant): Pair<String, String> {
        val scan = r.volumeTime?.let {
            "${r.site} scan ${WatchTime.time(it)}, ${Duration.between(it, now).toMinutes().coerceAtLeast(0)} min old when sent"
        } ?: "${r.site} scan, time unknown"
        return "Experimental · " + relayLine(m, home[0], home[1]) to listOfNotNull(
            official?.let { "NWS $it in force here. Follow that." },
            "$scan · ${m.detail}",
            "A radar guess by HookEcho on your phone. It can be wrong, and the storm has moved since the scan. " +
                "Not an NWS warning, and not a confirmed tornado.",
        ).joinToString("\n\n")
    }

    fun check(context: Context, r: Relayed, now: Instant = Instant.now()) {
        val settings = WatchSettings.load(context)
        if (!settings.relay || !settings.notifyRelay) return
        val home = settings.home(autoPosition(context)) ?: return
        val p = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        // A time ahead of the clock is from before the clock was set back, and says nothing.
        val lastAt = p.getLong("at", 0).takeIf { it in 1..now.epochSecond }?.let(Instant::ofEpochSecond)
        val m = due(r, home, p.getInt("rank", 0).takeIf { lastAt != null && Duration.between(lastAt, now) < QUIET } ?: 0, lastAt, now)
            ?: return
        if (!post(context, r, m, home, now)) return
        p.edit().putLong("at", now.epochSecond).putInt("rank", rank(m)).apply()
    }

    private fun post(context: Context, r: Relayed, m: RelayMark, home: DoubleArray, now: Instant): Boolean {
        if (Build.VERSION.SDK_INT >= 33 &&
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            return false
        }
        val nm = context.getSystemService(NotificationManager::class.java) ?: return false
        nm.deleteNotificationChannel(OLD_CHANNEL)
        if (nm.getNotificationChannel(CHANNEL) == null) {
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL, "Experimental tornado markers from your phone", NotificationManager.IMPORTANCE_DEFAULT).apply {
                    description = "HookEcho on your phone found a possible tornado signature near you. Not an NWS warning."
                    enableVibration(true)
                    vibrationPattern = longArrayOf(0, 200, 150, 200)
                },
            )
        }
        // Not counted as told when Android would drop it.
        if (!nm.areNotificationsEnabled() || nm.getNotificationChannel(CHANNEL)?.importance == NotificationManager.IMPORTANCE_NONE) return false
        val open = PendingIntent.getActivity(
            context, 1,
            Intent(context, MapActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val (title, body) = words(r, m, home, WarningComplication.current(context)?.event, now)
        val n = Notification.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_radar)
            .setContentTitle(title)
            .setContentText(body.substringBefore("\n\n"))
            .setStyle(Notification.BigTextStyle().bigText(body))
            .setColor(0xFFFF4FD8.toInt())
            .setCategory(Notification.CATEGORY_STATUS)
            .setContentIntent(open)
            // Gone when the scan no longer says anything about now.
            .setTimeoutAfter(Duration.between(now, (r.volumeTime ?: now).plus(QUIET)).toMillis().coerceAtLeast(1))
            .setAutoCancel(true)
            .build()
        nm.notify(ID, n)
        return true
    }
}
