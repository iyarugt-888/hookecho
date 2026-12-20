package io.hookecho.HookEcho

import android.content.Context
import android.util.Log
import com.google.android.gms.wearable.PutDataMapRequest
import com.google.android.gms.wearable.Wearable

/**
 * The phone's half of the watch companion link: the Rust app calls [send] (see
 * `platform::send_to_watch`) whenever the active pane's detections change, and this puts them on
 * the Wearable Data Layer, which carries them to HookEcho on a paired Wear OS watch over
 * Bluetooth or Wi-Fi. The watch's `RelayListener` picks them up.
 *
 * A data item rather than a message: the Data Layer keeps the latest one and delivers it when the
 * watch next connects, so a watch out of range catches up instead of missing it. Without Google
 * Play services (or with no watch paired) the put fails quietly.
 */
object WatchRelay {
    /** The data item path; the watch listens on it. */
    const val PATH = "/hookecho/detections"

    @JvmStatic
    fun send(context: Context, json: String) = sendAt(context, PATH, json)

    /**
     * Put [json] on the Data Layer at [path]: `/hookecho/detections`, `/hookecho/cells` (the storm
     * cells and their trends) or `/hookecho/forecast` (model lines the watch asked for).
     */
    @JvmStatic
    fun sendAt(context: Context, path: String, json: String) {
        if (!path.startsWith("/hookecho/")) return
        try {
            if (path == PATH) {
                val latest = RadarOffer.fromRelay(json, System.currentTimeMillis())
                RadarOffer.prefs(context).edit().putString("outgoing", latest?.json()).apply()
            }
            val req = PutDataMapRequest.create(path).apply {
                dataMap.putString("json", json)
                // Makes every send a change, so a heartbeat reaches the watch too.
                dataMap.putLong("sent", System.currentTimeMillis())
            }.asPutDataRequest().setUrgent()
            Wearable.getDataClient(context.applicationContext).putDataItem(req)
                .addOnFailureListener { Log.i("HookEcho", "watch relay: ${it.message}") }
        } catch (t: Throwable) {
            Log.i("HookEcho", "watch relay unavailable: ${t.message}")
        }
    }
}
