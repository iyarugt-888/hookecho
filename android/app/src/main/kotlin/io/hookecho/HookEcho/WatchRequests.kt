package io.hookecho.HookEcho

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import com.google.android.gms.wearable.DataEvent
import com.google.android.gms.wearable.DataEventBuffer
import com.google.android.gms.wearable.DataMapItem
import com.google.android.gms.wearable.MessageEvent
import com.google.android.gms.wearable.WearableListenerService
import java.io.File

/**
 * Requests from HookEcho on the watch (the other half of [WatchRelay]): "open this view on the
 * phone" carries a `hookecho://goto/SITE,lon,lat,zoom` link. Written to `goto.txt`, which the app
 * picks up within a second when it is open; when it is not, Android does not let a background
 * service open it, so a notification offers the tap instead.
 */
class WatchRequests : WearableListenerService() {
    override fun onRequest(node: String, path: String, data: ByteArray): com.google.android.gms.tasks.Task<ByteArray> {
        val reply = if (path == RadarOffer.PATH) RadarOffer.receive(this, node, data) else "unsupported"
        if (reply == "ready") runCatching {
            post(Intent(this, FacePicker::class.java), "Radar view from watch", "Review before opening on the phone")
        }
        return com.google.android.gms.tasks.Tasks.forResult(reply.toByteArray())
    }

    /** Each watch's self-update report (WatchUpdater.kt there); the item's host is the watch. */
    override fun onDataChanged(events: DataEventBuffer) {
        for (e in events) {
            e.dataItem.uri.host?.let { RuleSync.heard(this, it) }
            if (e.type == DataEvent.TYPE_CHANGED && e.dataItem.uri.path == RuleLink.STATE) {
                RuleSync.note(this, e.dataItem.uri.host ?: continue, DataMapItem.fromDataItem(e.dataItem).dataMap.getString("json"))
                continue
            }
            if(e.type==DataEvent.TYPE_CHANGED && e.dataItem.uri.path==DailyConfig.CONFIG){
                val node=e.dataItem.uri.host ?: continue
                val config=DailyConfig.parse(DataMapItem.fromDataItem(e.dataItem).dataMap.getString("config")) ?: continue
                DailyWorker.configure(this,node,config)
                continue
            }
            if (e.type != DataEvent.TYPE_CHANGED || e.dataItem.uri.path != WatchUpdateSync.PATH_STATUS) continue
            val node = e.dataItem.uri.host ?: continue
            val json = DataMapItem.fromDataItem(e.dataItem).dataMap.getString("json") ?: continue
            WatchUpdateSync.onStatus(this, node, json)
        }
    }

    override fun onMessageReceived(event: MessageEvent) {
        RuleSync.heard(this, event.sourceNodeId)
        if (event.path == PointLink.REQUEST || event.path == PointLink.CANCEL) return PointWorker.receive(this, event)
        if (event.data.size > 4096) return
        if (event.path == PATH_FORECAST) return forecast(String(event.data, Charsets.UTF_8))
        if (event.path == PATH_BACKGROUND) return ForecastWorker.fromWatch(this, String(event.data, Charsets.UTF_8))
        if (event.path != PATH_OPEN) return
        val link = String(event.data, Charsets.UTF_8)
        if (!link.startsWith("hookecho://goto/")) return
        runCatching { File(filesDir, "goto.txt").writeText(link) }
        val open = Intent(this, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra(MainActivity.EXTRA_GOTO, link)
        runCatching { startActivity(open) }
        runCatching { notify(open, link) }
    }

    /**
     * The watch wants model forecast lines at a point: hand the request to the app through
     * a bounded inbox (written whole, then renamed, so the app never reads half of it). The
     * app reads the models while it is on screen; when it is not, a notification asks for a tap.
     */
    @Synchronized
    private fun forecast(json: String) {
        if (json.length > 4096 || !json.trimStart().startsWith("{")) return
        runCatching {
            val dir = File(filesDir, "watch_requests").apply { mkdirs() }
            val now = System.currentTimeMillis()
            val pending = dir.listFiles().orEmpty().filter {
                if (now - it.lastModified() < 900_000) true else {
                    it.delete()
                    false
                }
            }
            if (pending.size >= 6 || pending.any { it.readText() == json }) return
            val tmp = File.createTempFile("$now-", ".tmp", dir)
            tmp.writeText(json)
            check(tmp.renameTo(File(dir, "${tmp.nameWithoutExtension}.json")))
        }.getOrElse { return }
        if (MainActivity.visible) return
        val open = Intent(this, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        runCatching { startActivity(open) }
        runCatching {
            post(open, "Your watch asked for a forecast", "Open HookEcho so the phone can read the models")
        }
    }

    private fun notify(open: Intent, link: String) {
        val site = link.removePrefix("hookecho://goto/").substringBefore(",")
        post(open, "Open $site from your watch", "Tap to show the watch's view in HookEcho")
    }

    private fun post(open: Intent, title: String, text: String) {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        if (nm.getNotificationChannel(CHANNEL) == null) {
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL, "From your watch", NotificationManager.IMPORTANCE_DEFAULT),
            )
        }
        val pi = PendingIntent.getActivity(this, 7, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        nm.notify(
            0x7A7C,
            Notification.Builder(this, CHANNEL)
                .setSmallIcon(android.R.drawable.ic_menu_mylocation)
                .setContentTitle(title)
                .setContentText(text)
                .setContentIntent(pi)
                .setAutoCancel(true)
                .setTimeoutAfter(5 * 60_000L)
                .build(),
        )
    }

    companion object {
        const val PATH_OPEN = "/hookecho/open"
        const val PATH_FORECAST = "/hookecho/forecast-request"
        /** The watch's choices for the background forecast (interval, products, its position). */
        const val PATH_BACKGROUND = "/hookecho/forecast-bg-config"
        private const val CHANNEL = "from_watch"
    }
}
