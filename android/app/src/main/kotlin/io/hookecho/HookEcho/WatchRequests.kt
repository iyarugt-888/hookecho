package io.hookecho.HookEcho

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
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
    override fun onMessageReceived(event: MessageEvent) {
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

    private fun notify(open: Intent, link: String) {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        if (nm.getNotificationChannel(CHANNEL) == null) {
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL, "From your watch", NotificationManager.IMPORTANCE_DEFAULT),
            )
        }
        val pi = PendingIntent.getActivity(this, 7, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val site = link.removePrefix("hookecho://goto/").substringBefore(",")
        nm.notify(
            0x7A7C,
            Notification.Builder(this, CHANNEL)
                .setSmallIcon(android.R.drawable.ic_menu_mylocation)
                .setContentTitle("Open $site from your watch")
                .setContentText("Tap to show the watch's view in HookEcho")
                .setContentIntent(pi)
                .setAutoCancel(true)
                .setTimeoutAfter(5 * 60_000L)
                .build(),
        )
    }

    companion object {
        const val PATH_OPEN = "/hookecho/open"
        private const val CHANNEL = "from_watch"
    }
}
