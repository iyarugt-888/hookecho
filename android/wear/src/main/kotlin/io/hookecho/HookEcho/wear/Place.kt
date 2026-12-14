package io.hookecho.HookEcho.wear

import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.location.LocationManager
import android.os.Build
import android.os.CancellationSignal
import java.util.concurrent.Executors

private const val FIX_PREFS = "watch_fix"

/** The last fresh fix this app got, so the tile and complication have one when the OS has none. */
fun savedFix(context: Context): DoubleArray? {
    val p = context.getSharedPreferences(FIX_PREFS, Context.MODE_PRIVATE)
    val lat = p.getFloat("lat", Float.NaN).toDouble()
    val lon = p.getFloat("lon", Float.NaN).toDouble()
    return if (lat.isNaN() || lon.isNaN()) null else doubleArrayOf(lat, lon)
}

private fun saveFix(context: Context, fix: DoubleArray) {
    context.getSharedPreferences(FIX_PREFS, Context.MODE_PRIVATE).edit()
        .putFloat("lat", fix[0].toFloat()).putFloat("lon", fix[1].toFloat()).apply()
}

/** The watch's position for Automatic mode: the OS's last known one, else this app's last fix. */
fun autoPosition(context: Context): DoubleArray? = lastPosition(context) ?: savedFix(context)

/**
 * Ask the OS for a fresh fix (fused, network or GPS, whichever is on), at most [timeoutMs] long;
 * [done] gets it (also saved for the tile and complication), or null. A watch that no app has
 * asked for a position has no last known one, so Automatic needs this on first use.
 */
@SuppressLint("MissingPermission")
fun requestFix(context: Context, timeoutMs: Long = 20_000, done: (DoubleArray?) -> Unit) {
    val granted = context.checkSelfPermission(android.Manifest.permission.ACCESS_COARSE_LOCATION) ==
        PackageManager.PERMISSION_GRANTED
    val lm = context.getSystemService(LocationManager::class.java)
    if (!granted || lm == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
        done(autoPosition(context))
        return
    }
    val order = buildList {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) add(LocationManager.FUSED_PROVIDER)
        add(LocationManager.NETWORK_PROVIDER)
        add(LocationManager.GPS_PROVIDER)
    }
    val provider = order.firstOrNull { runCatching { lm.isProviderEnabled(it) }.getOrDefault(false) }
    if (provider == null) {
        done(autoPosition(context))
        return
    }
    val cancel = CancellationSignal()
    val executor = Executors.newSingleThreadScheduledExecutor()
    var answered = false
    val answer: (DoubleArray?) -> Unit = { fix ->
        synchronized(cancel) {
            if (!answered) {
                answered = true
                fix?.let { saveFix(context, it) }
                done(fix ?: autoPosition(context))
                executor.shutdown()
            }
        }
    }
    executor.schedule({ cancel.cancel(); answer(null) }, timeoutMs, java.util.concurrent.TimeUnit.MILLISECONDS)
    runCatching {
        lm.getCurrentLocation(provider, cancel, executor) { loc ->
            answer(loc?.let { doubleArrayOf(it.latitude, it.longitude) })
        }
    }.onFailure { answer(null) }
}

/** Where "near me" is: [WatchSettings.home], else the site. */
fun homePoint(context: Context, settings: WatchSettings, site: Site): DoubleArray =
    settings.home(autoPosition(context)) ?: doubleArrayOf(site.lat, site.lon)

/** The site to show: the chosen one, else the nearest to "me", else KTLX. */
fun pickSite(context: Context, settings: WatchSettings, sites: List<Site>): Site {
    val phone = if (settings.site == PHONE_SITE) Relay.load(context)?.takeIf { it.fresh(java.time.Instant.now()) }?.site else null
    sites.firstOrNull { it.id == wantedSite(settings.site, phone) }?.let { return it }
    val here = settings.home(autoPosition(context))
    if (here != null) Sites.nearest(sites, here[0], here[1], 1).firstOrNull()?.let { return it }
    return sites.firstOrNull { it.id == "KTLX" } ?: sites.first()
}

/** [requestFix] as a suspending call, for the map screen. */
suspend fun freshFix(context: Context): DoubleArray? =
    kotlinx.coroutines.suspendCancellableCoroutine { cont ->
        requestFix(context) { fix -> if (cont.isActive) cont.resumeWith(Result.success(fix)) }
    }
