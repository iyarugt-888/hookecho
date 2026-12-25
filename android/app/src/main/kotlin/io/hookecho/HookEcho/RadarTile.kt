package io.hookecho.HookEcho

import android.app.PendingIntent
import android.content.Intent
import android.service.quicksettings.TileService
import androidx.core.service.quicksettings.PendingIntentActivityWrapper
import androidx.core.service.quicksettings.TileServiceCompat

/**
 * Quick-settings tile: open the radar from the pull-down shade.
 *
 * Deliberately nothing more. A tile that showed live warning state would need its own polling, and
 * that already exists as the alert service and the widget; this is the two-swipe path to the map
 * when the sky goes green.
 */
class RadarTile : TileService() {
    override fun onClick() {
        super.onClick()
        val intent = Intent(this, MainActivity::class.java)
            .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        // AndroidX selects the Intent overload through API 33 and an immutable
        // PendingIntent on API 34+, where the old overload throws.
        TileServiceCompat.startActivityAndCollapse(
            this,
            PendingIntentActivityWrapper(this, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT, false),
        )
    }
}
