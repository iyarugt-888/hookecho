package io.hookecho.HookEcho.wear

import android.app.*
import android.content.*
import android.content.pm.PackageInstaller
import android.os.Build
import io.hookecho.HookEcho.FaceCatalog
import kotlinx.coroutines.flow.MutableStateFlow

/** A paired phone may invite, never install. The tap opens a private review screen. */
internal fun offerFace(context: Context, data: ByteArray): String {
    val face = FaceCatalog.parse(data) ?: return "unsupported"
    if (Build.VERSION.SDK_INT < 34) return "old"
    val nm = context.getSystemService(NotificationManager::class.java)
    val channel = "faces"
    if (!nm.areNotificationsEnabled()) return "blocked"
    nm.createNotificationChannel(NotificationChannel(channel, "Watch face setup", NotificationManager.IMPORTANCE_DEFAULT))
    if (nm.getNotificationChannel(channel)?.importance == NotificationManager.IMPORTANCE_NONE) return "blocked"
    val open = Intent(context, FaceGallery::class.java).putExtra("face", face.key)
    val pending = PendingIntent.getActivity(context, face.ordinal, open,
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    return runCatching {
        nm.notify("face", face.ordinal, Notification.Builder(context, channel)
            .setSmallIcon(R.drawable.ic_radar).setContentTitle("Set up " + face.title)
            .setContentText("Review this HookEcho watch face").setLocalOnly(true)
            .setContentIntent(pending).setAutoCancel(true).setTimeoutAfter(600000).build())
        "offered"
    }.getOrDefault("blocked")
}

internal data class FaceState(val face: FaceCatalog, val text: String,
                             val busy: Boolean = false, val confirm: Intent? = null,
                             val session: Int = -1)

internal object FaceInstall {
    val state = MutableStateFlow<FaceState?>(null)

    @Synchronized fun cancel(context: Context, pending: FaceState) {
        if (pending != state.value || pending.session < 0) return
        runCatching { context.packageManager.packageInstaller.abandonSession(pending.session) }
        state.value = FaceState(pending.face, "Installation cancelled")
    }

    /** Only app-bundled assets enter the system installer. Always require user approval. */
    @Synchronized fun start(context: Context, face: FaceCatalog) {
        if (Build.VERSION.SDK_INT < 34 || state.value?.busy == true) return
        val app = context.applicationContext
        state.value = FaceState(face, "Preparing…", true)
        Thread {
            val installer = app.packageManager.packageInstaller
            var id = -1
            try {
                // Recover only our own interrupted face installs after process death.
                for (old in installer.mySessions) {
                    if (old.appPackageName == face.pkg) runCatching { installer.abandonSession(old.sessionId) }
                }
                val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
                    setAppPackageName(face.pkg)
                    setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED)
                }
                id = installer.createSession(params)
                installer.openSession(id).use { session ->
                    app.assets.open("faces/" + face.key + ".apk").use { input ->
                        session.openWrite("base.apk", 0, -1).use { out ->
                            input.copyTo(out)
                            session.fsync(out)
                        }
                    }
                    val intent = Intent(app, FaceResult::class.java).setAction(face.key)
                    val pending = PendingIntent.getBroadcast(app, id, intent,
                        PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
                    state.value = FaceState(face, "Waiting for Wear OS", true, session = id)
                    session.commit(pending.intentSender)
                }
            } catch (e: Exception) {
                if (id >= 0) runCatching { installer.abandonSession(id) }
                state.value = FaceState(face, "Install unavailable. Check permissions and free space.")
            }
        }.start()
    }
}

class FaceResult : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val face = FaceCatalog.values().firstOrNull { it.key == intent.action } ?: return
        val id = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
        val pending = FaceInstall.state.value
        if (pending != null && (pending.session != id || pending.face != face)) return
        val result = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        val next = if (Build.VERSION.SDK_INT >= 34 && result == PackageInstaller.STATUS_PENDING_USER_ACTION)
            intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java) else null
        val text = when (result) {
            PackageInstaller.STATUS_SUCCESS -> "Installed · Add from the face picker"
            PackageInstaller.STATUS_FAILURE_ABORTED -> "Installation cancelled"
            PackageInstaller.STATUS_FAILURE_CONFLICT -> "Conflicting version or signing key"
            PackageInstaller.STATUS_FAILURE_BLOCKED -> "Installation blocked by system policy"
            PackageInstaller.STATUS_FAILURE_STORAGE -> "Free up watch storage"
            PackageInstaller.STATUS_PENDING_USER_ACTION -> if (next != null) "Confirm with Wear OS" else "Confirmation unavailable"
            else -> "Installation failed · Try again"
        }
        FaceInstall.state.value = FaceState(face, text, next != null, next, id)
    }
}
