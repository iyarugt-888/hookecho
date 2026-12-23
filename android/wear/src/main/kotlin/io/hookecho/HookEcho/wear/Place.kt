package io.hookecho.HookEcho.wear

import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.location.Location
import android.location.LocationManager
import android.os.Build
import android.os.CancellationSignal
import java.util.concurrent.Executors

private const val FIX_PREFS = "watch_fix"

private fun Location.fix() = WatchFix(latitude, longitude, time,
    if (hasAccuracy()) accuracy else Float.NaN, provider.orEmpty())

private fun saveFix(context: Context, fix: WatchFix) {
    context.getSharedPreferences(FIX_PREFS, Context.MODE_PRIVATE).edit()
        .putFloat("lat", fix.lat.toFloat()).putFloat("lon", fix.lon.toFloat())
        .putLong("measured", fix.measured).putFloat("accuracy", fix.accuracy)
        .putString("provider", fix.provider).apply()
}

private fun Context.canLocate() = checkSelfPermission(android.Manifest.permission.ACCESS_COARSE_LOCATION) ==
    PackageManager.PERMISSION_GRANTED

@SuppressLint("MissingPermission")
internal fun currentFix(context: Context): WatchFix? {
    if (!context.canLocate()) return null
    val lm = context.getSystemService(LocationManager::class.java) ?: return null
    if (!lm.isLocationEnabled) return null
    val p = context.getSharedPreferences(FIX_PREFS, Context.MODE_PRIVATE)
    val saved = WatchFix(p.getFloat("lat", Float.NaN).toDouble(), p.getFloat("lon", Float.NaN).toDouble(),
        p.getLong("measured", 0), p.getFloat("accuracy", Float.NaN), p.getString("provider", null).orEmpty())
    val now = System.currentTimeMillis()
    val latest = runCatching {
        lm.getProviders(true).mapNotNull { runCatching { lm.getLastKnownLocation(it)?.fix() }.getOrNull() }
    }.getOrDefault(emptyList())
    // A newer inaccurate fix must not silently restore an older location.
    return (latest + saved).maxByOrNull { it.measured }?.takeIf { it.valid(now) && context.canLocate() }
}

fun autoPosition(context: Context): DoubleArray? =
    currentFix(context)?.let { doubleArrayOf(it.lat, it.lon) }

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
    val answer: (WatchFix?) -> Unit = { fix ->
        synchronized(cancel) {
            if (!answered) {
                answered = true
                fix?.takeIf { context.canLocate() && it.valid(System.currentTimeMillis()) }?.let { saveFix(context, it) }
                done(autoPosition(context))
                executor.shutdown()
            }
        }
    }
    executor.schedule({ cancel.cancel(); answer(null) }, timeoutMs, java.util.concurrent.TimeUnit.MILLISECONDS)
    runCatching {
        lm.getCurrentLocation(provider, cancel, executor) { loc ->
            answer(loc?.fix())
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
