package io.hookecho.HookEcho.auto

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.location.Location
import android.location.LocationManager
import android.os.Build
import android.os.CancellationSignal
import java.time.Duration
import java.time.Instant
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit

/** Where the phone was at [at]. */
class CarFix(val lat: Double, val lon: Double, val at: Instant)

/**
 * Where the phone is, or null without the permission or a fix. The system's last known position
 * is only as fresh as the last app that asked for one, so an older one than [FRESH_S] is asked
 * for again. Blocks for up to [WAIT_S]; the old one is the answer when nothing newer comes.
 */
@SuppressLint("MissingPermission")
fun carFix(context: Context, now: Instant = Instant.now()): CarFix? {
    val allowed = listOf(Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION)
        .any { context.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }
    if (!allowed) return null
    val lm = context.getSystemService(LocationManager::class.java) ?: return null
    val on = runCatching { lm.getProviders(true) }.getOrNull().orEmpty()
    val last = on.mapNotNull { p -> runCatching { lm.getLastKnownLocation(p) }.getOrNull() }.maxByOrNull { it.time }
    val best = if (last != null && Duration.between(Instant.ofEpochMilli(last.time), now).seconds <= FRESH_S) last
    else listOfNotNull(last, askNow(lm, on)).maxByOrNull { it.time }
    return best?.let { CarFix(it.latitude, it.longitude, Instant.ofEpochMilli(it.time)) }
}

@SuppressLint("MissingPermission")
private fun askNow(lm: LocationManager, on: List<String>): Location? {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return null
    val provider = listOf("fused", LocationManager.GPS_PROVIDER, LocationManager.NETWORK_PROVIDER)
        .firstOrNull { it in on } ?: return null
    val cancel = CancellationSignal()
    val got = CompletableFuture<Location?>()
    return runCatching {
        lm.getCurrentLocation(provider, cancel, { it.run() }) { got.complete(it) }
        got.get(WAIT_S, TimeUnit.SECONDS)
    }.onFailure { cancel.cancel() }.getOrNull()
}

private const val FRESH_S = 60L
private const val WAIT_S = 8L
