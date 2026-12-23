package io.hookecho.HookEcho

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.location.LocationManager
import android.util.Log
import androidx.work.Constraints
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.TimeUnit

/**
 * The watch's background forecast: every few hours (Settings › *Watch forecast in the
 * background*, or the watch's own settings), even with HookEcho closed, read the newest HRRR run
 * at your location and send it to the watch's forecast tile (`/hookecho/forecast-bg`).
 *
 * The reading is the app's own (`nativeForecast` → `watch_link::background_forecast` in Rust: the
 * forecast window's model code, the same leads and units), loaded from the app's library here, so
 * nothing is computed twice in two languages.
 *
 * Where: the watch’s configured point, else the phone’s last known position, else
 * nothing is read. What: the products the watch's tile shows ([Config.products]).
 */
class ForecastWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        val context = applicationContext
        val cfg = Config.load(context)
        if (cfg.hours == 0 && !inputData.getBoolean(KEY_NOW, false)) return Result.success()
        val watch = cfg.watchPosition()
        val at = watch ?: phonePosition(context) ?: return Result.success()
        val request = request(at[0], at[1], cfg.products)
        val json = runCatching {
            System.loadLibrary("hookecho")
            nativeForecast(request, cfg.fahrenheit)
        }.onFailure { Log.w("HookEcho", "background forecast: ${it.message}") }.getOrNull()
        if (json.isNullOrEmpty()) return if (runAttemptCount < 2) Result.retry() else Result.success()
        val out = runCatching {
            JSONObject(json).put("every_h", cfg.hours).put("where", if (watch == null) "phone" else "watch").toString()
        }.getOrDefault(json)
        runCatching { File(context.filesDir, LAST).writeText(out) }
        WatchRelay.sendAt(context, PATH, out)
        return Result.success()
    }

    /** The background forecast's settings, in a file the app (Rust) reads back at start. */
    data class Config(
        val hours: Int = 0,
        val fahrenheit: Boolean = true,
        val products: List<String> = DEFAULT_PRODUCTS,
        val watchLat: Double = Double.NaN,
        val watchLon: Double = Double.NaN,
    ) {
        fun watchPosition(): DoubleArray? = if (watchLat !in -90.0..90.0 || watchLon !in -180.0..180.0) null else doubleArrayOf(watchLat, watchLon)

        fun json(): String = JSONObject()
            .put("hours", hours)
            .put("fahrenheit", fahrenheit)
            .put("products", JSONArray(products))
            .apply { if (!watchLat.isNaN()) put("watch_lat", watchLat).put("watch_lon", watchLon) }
            .toString()

        companion object {
            fun parse(text: String): Config = runCatching {
                val o = JSONObject(text)
                val p = o.optJSONArray("products")?.let { a -> (0 until a.length()).map { a.optString(it) }.filter { it.isNotEmpty() } }
                Config(
                    hours = o.optInt("hours", 0).takeIf { it in HOURS } ?: 0,
                    fahrenheit = o.optBoolean("fahrenheit", true),
                    products = p?.takeIf { it.isNotEmpty() }?.take(MAX_PRODUCTS) ?: DEFAULT_PRODUCTS,
                    watchLat = o.optDouble("watch_lat", Double.NaN),
                    watchLon = o.optDouble("watch_lon", Double.NaN),
                )
            }.getOrDefault(Config())

            fun load(context: Context): Config =
                File(context.filesDir, FILE).takeIf { it.exists() }?.let { runCatching { parse(it.readText()) }.getOrNull() } ?: Config()

            fun save(context: Context, c: Config) {
                runCatching { File(context.filesDir, FILE).writeText(c.json()) }
            }
        }
    }

    companion object {
        const val PATH = "/hookecho/forecast-bg"
        /** The file the app shares with this worker (`paths::watch_forecast_config`). */
        const val FILE = "watch_forecast_cfg.json"
        private const val LAST = "watch_forecast_last.json"
        private const val NAME = "watch-forecast"
        private const val NAME_NOW = "watch-forecast-now"
        private const val KEY_NOW = "now"
        val HOURS = listOf(0, 1, 2, 4, 6, 8, 12)
        val DEFAULT_PRODUCTS = listOf("t2m", "cape", "refc", "precip")
        const val MAX_PRODUCTS = 6

        /** The request `watch_link.rs` parses: the HRRR over the next day at [lat], [lon]. */
        fun request(lat: Double, lon: Double, products: List<String>): String = JSONObject()
            .put("id", "bg")
            .put("lat", Math.round(lat * 1000) / 1000.0)
            .put("lon", Math.round(lon * 1000) / 1000.0)
            .put("products", JSONArray(products))
            .put("models", JSONArray(listOf("hrrr")))
            .put("hours", 24)
            .toString()

        @JvmStatic
        external fun nativeForecast(request: String, fahrenheit: Boolean): String

        @JvmStatic
        external fun nativeMapCache(filesDir: String)

        @JvmStatic
        external fun nativeCancel(token: String)

        /** From the app's settings (Rust, `platform::configure_watch_forecast`). */
        @JvmStatic
        fun configure(context: Context, hours: Int, fahrenheit: Boolean) {
            val old = Config.load(context)
            val c = old.copy(hours = hours.takeIf { it in HOURS } ?: 0, fahrenheit = fahrenheit)
            Config.save(context, c)
            schedule(context, c.hours, replace = c.hours != old.hours)
        }

        /**
         * From the watch (`WatchRequests.kt`): `{"hours":4,"products":[...],"lat":..,"lon":..,
         * "now":true}`, any part left out kept as it was. "now" reads one at once.
         */
        fun fromWatch(context: Context, json: String) {
            val o = runCatching { JSONObject(json) }.getOrNull() ?: return
            val old = Config.load(context)
            val products = o.optJSONArray("products")?.let { a -> (0 until a.length()).map { a.optString(it) }.filter { it.isNotEmpty() } }
            val c = old.copy(
                hours = if (o.has("hours")) o.optInt("hours").takeIf { it in HOURS } ?: old.hours else old.hours,
                products = products?.takeIf { it.isNotEmpty() }?.take(MAX_PRODUCTS) ?: old.products,
                watchLat = o.optDouble("lat", old.watchLat),
                watchLon = o.optDouble("lon", old.watchLon),
            )
            Config.save(context, c)
            if (c.hours != old.hours) schedule(context, c.hours, replace = true)
            if (o.optBoolean("now") || c.products != old.products) runNow(context)
        }

        fun schedule(context: Context, hours: Int, replace: Boolean = false) {
            val wm = WorkManager.getInstance(context)
            if (hours <= 0) {
                wm.cancelUniqueWork(NAME)
                return
            }
            val work = PeriodicWorkRequestBuilder<ForecastWorker>(hours.toLong(), TimeUnit.HOURS)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build()
            wm.enqueueUniquePeriodicWork(
                NAME,
                if (replace) ExistingPeriodicWorkPolicy.UPDATE else ExistingPeriodicWorkPolicy.KEEP,
                work,
            )
        }

        fun runNow(context: Context) {
            val work = OneTimeWorkRequestBuilder<ForecastWorker>()
                .setInputData(androidx.work.workDataOf(KEY_NOW to true))
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build()
            WorkManager.getInstance(context).enqueueUniqueWork(NAME_NOW, ExistingWorkPolicy.REPLACE, work)
        }

        /** When the forecast on file was read (epoch seconds), for the watch screen; null with none. */
        fun lastRead(context: Context): Long? =
            File(context.filesDir, LAST).lastModified().takeIf { it > 0 }?.let { it / 1000 }

        /** The phone's last known position, when location is allowed; null otherwise. */
        @SuppressLint("MissingPermission")
        fun phonePosition(context: Context): DoubleArray? {
            val granted = listOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)
                .any { context.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }
            if (!granted) return null
            val lm = context.getSystemService(LocationManager::class.java) ?: return null
            return runCatching {
                lm.getProviders(true)
                    .mapNotNull { lm.getLastKnownLocation(it) }
                    .maxByOrNull { it.time }
                    ?.let { doubleArrayOf(it.latitude, it.longitude) }
            }.getOrNull()
        }
    }
}
