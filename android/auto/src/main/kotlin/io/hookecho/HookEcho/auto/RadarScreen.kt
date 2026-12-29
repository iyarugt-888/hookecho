package io.hookecho.HookEcho.auto

import android.Manifest
import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.car.app.CarContext
import androidx.car.app.CarToast
import androidx.car.app.Screen
import androidx.car.app.model.CarIcon
import androidx.car.app.model.Template
import androidx.core.graphics.drawable.IconCompat
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import io.hookecho.HookEcho.wear.Product
import io.hookecho.HookEcho.wear.Radar
import io.hookecho.HookEcho.wear.Site
import io.hookecho.HookEcho.wear.Sites
import io.hookecho.HookEcho.wear.StormCells
import io.hookecho.HookEcho.wear.View
import io.hookecho.HookEcho.wear.loadSites
import java.time.Instant
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The car's one radar screen. Every [REFRESH_MS] while the [session] is on screen, the alert
 * screens on top of it included, it reads the phone's position (no Play Services), picks the nearest site unless the driver chose one, fetches the newest scan, works
 * out the strongest echo within 15 km of the car and fetches the NWS alerts for that point.
 */
class RadarScreen(carContext: CarContext, private val session: Lifecycle) : Screen(carContext), CarActions {
    private val prefs = carContext.getSharedPreferences("car", Context.MODE_PRIVATE)
    private val sites: List<Site> by lazy { runCatching { loadSites(carContext) }.getOrDefault(emptyList()) }
    private val radar: Radar? = runCatching { Radar() }.getOrNull()
    private val io = Executors.newSingleThreadExecutor { Thread(it, "hookecho-car-io") }
    private val main = Handler(Looper.getMainLooper())
    private val queued = AtomicBoolean(false)

    /** Changed on the main thread only. */
    @Volatile private var model = CarModel(
        site = null,
        product = Product.saved(prefs.getString("product", null), prefs.getBoolean("velocity", false)),
        view = View(35.333, -97.278, CarModel.DEFAULT_ZOOM),
    )

    private val surface: CarMapSurface? = radar?.let { r ->
        CarMapSurface(r, { model }) { change ->
            val s = surfaceSize()
            update(model.change(s.first, s.second), radarChanged = true, redrawTemplate = false)
        }
    }

    private val mapAllowed = carContext.carAppApiLevel >= 7 && surface != null

    private val icons = CarIcons(
        icon(R.drawable.ic_zoom_in),
        icon(R.drawable.ic_zoom_out),
        icon(R.drawable.ic_my_location),
        icon(R.drawable.ic_refresh),
        icon(R.drawable.ic_car_radar),
    )

    private val tick = object : Runnable {
        override fun run() {
            refresh()
            // The ages on screen grow even while a request hangs.
            redraw()
            main.postDelayed(this, REFRESH_MS)
        }
    }

    // The session's, not this screen's: a screen stops when another opens on top of it.
    private val ticking = object : DefaultLifecycleObserver {
        override fun onStart(owner: LifecycleOwner) {
            main.removeCallbacks(tick)
            main.post(tick)
        }

        override fun onStop(owner: LifecycleOwner) = main.removeCallbacks(tick)
    }

    init {
        lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onCreate(owner: LifecycleOwner) {
                if (mapAllowed) carContext.getCarService(androidx.car.app.AppManager::class.java).setSurfaceCallback(surface)
            }

            override fun onDestroy(owner: LifecycleOwner) {
                session.removeObserver(ticking)
                main.removeCallbacksAndMessages(null)
                io.shutdownNow()
                surface?.close()
                radar?.close()
            }
        })
        session.addObserver(ticking)
    }

    override fun onGetTemplate(): Template = CarTemplates.radar(model, Instant.now(), icons, this, mapAllowed)

    private fun icon(id: Int) = CarIcon.Builder(IconCompat.createWithResource(carContext, id)).build()

    private fun surfaceSize(): Pair<Int, Int> = (surface?.width ?: 0) to (surface?.height ?: 0)

    private fun update(next: CarModel, radarChanged: Boolean, redrawTemplate: Boolean = true) {
        model = next
        surface?.requestDraw(radarChanged)
        if (redrawTemplate) redraw()
    }

    /** Whichever screen is on top; the library ignores one that is not showing. */
    private fun redraw() {
        invalidate()
        runCatching { screenManager.top }.getOrNull()?.takeIf { it is AlertsScreen || it is AlertScreen }?.invalidate()
    }

    override fun zoomIn() = update(model.zoomIn(), radarChanged = true, redrawTemplate = false)
    override fun zoomOut() = update(model.zoomOut(), radarChanged = true, redrawTemplate = false)
    override fun recentre() = update(model.recentre(), radarChanged = true, redrawTemplate = false)
    override fun refresh() {
        if (!queued.compareAndSet(false, true)) return
        runCatching {
            io.execute {
                queued.set(false)
                runCatching { load() }.onFailure {
                    main.post { update(model.copy(loading = false, problem = "Could not update"), radarChanged = false) }
                }
            }
        }
    }

    override fun toggleProduct() {
        val next = model.product.next()
        prefs.edit().putString("product", next.name).apply()
        update(model.copy(product = next, scan = null, strongest = null, loading = true), radarChanged = true)
        refresh()
    }

    override fun openAlerts() {
        screenManager.push(AlertsScreen(carContext) { model })
    }

    override fun openSites() {
        val p = model.position ?: model.site?.let { doubleArrayOf(it.lat, it.lon) }
        if (p == null) {
            CarToast.makeText(carContext, "Still looking for the nearest radar", CarToast.LENGTH_SHORT).show()
            return
        }
        screenManager.push(
            SitesScreen(carContext, Sites.nearest(sites, p[0], p[1], CarTemplates.MAX_LIST - 1), prefs.getString("site", null)) { id ->
                prefs.edit().putString("site", id).apply()
                update(model.copy(scan = null, strongest = null, loading = true, following = true), radarChanged = true)
                refresh()
            },
        )
    }

    override fun askLocation() {
        carContext.requestPermissions(listOf(Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION)) { granted, _ ->
            if (granted.isNotEmpty()) refresh()
            else CarToast.makeText(carContext, "Location stays off; showing the radar site", CarToast.LENGTH_LONG).show()
        }
    }

    /** One refresh, on [io]; what it found is applied on the main thread, over any gesture since. */
    private fun load() {
        val before = model
        val fix = carFix(carContext)
        val position = fix?.let { doubleArrayOf(it.lat, it.lon) }
        val chosen = prefs.getString("site", null)
        val site = sites.firstOrNull { it.id == chosen }
            ?: position?.let { Sites.nearest(sites, it[0], it[1], 1).firstOrNull() }
            ?: before.site
            ?: sites.firstOrNull { it.id == "KTLX" }
        val alerts = position?.let { CarAlerts.fetch(it[0], it[1]) }
        val checked = Instant.now()
        if (site != null) radar?.load(site, before.product, 1)
        val home = position ?: site?.let { doubleArrayOf(it.lat, it.lon) }
        val strongest = home?.let { radar?.strongestNear(it[0], it[1], CarModel.NEAR_KM) }
        val scan = site?.let { radar?.newestScan() }
        val problem = when {
            site == null -> "No radar sites in this build"
            radar == null -> "The radar library is missing from this build"
            else -> radar.problem
        }
        // Storm cells: a few kB; keep the last ones for this site when a fetch fails.
        val storms = site?.let { StormCells.fetch(it.id) }
        main.post {
            val m = model.checkedAlerts(position, fix?.at, alerts, checked)
            // The driver picked another product or site meanwhile; its own load is queued.
            if (model.product != before.product || prefs.getString("site", null) != chosen) {
                update(m, radarChanged = false)
                return@post
            }
            val next = m.copy(
                site = site,
                storms = storms ?: m.storms.takeIf { m.site == site },
                scan = scan,
                strongest = strongest,
                problem = problem,
                loading = false,
            )
            update(if (next.following || m.site == null) next.recentre() else next, radarChanged = true)
        }
    }

    companion object {
        const val REFRESH_MS = 120_000L
    }
}

/** The alerts list, then one alert; both follow the checks made while they are open. */
class AlertsScreen(carContext: CarContext, private val model: () -> CarModel) : Screen(carContext) {
    override fun onGetTemplate(): Template = CarTemplates.alerts(model(), Instant.now()) { a ->
        screenManager.push(AlertScreen(carContext, a, model))
    }
}

class AlertScreen(carContext: CarContext, private val alert: CarAlert, private val model: () -> CarModel) : Screen(carContext) {
    override fun onGetTemplate(): Template {
        val m = model()
        // Only a check that worked can say it is gone.
        val listed = m.alertsFailed || m.alerts?.any { it.id == alert.id } != false
        return CarTemplates.alert(alert, Instant.now(), listed)
    }
}

/** The radar site picker: nearest (follows the car) or one of the closest sites. */
class SitesScreen(
    carContext: CarContext,
    private val nearest: List<Site>,
    private val chosen: String?,
    private val pick: (String?) -> Unit,
) : Screen(carContext) {
    override fun onGetTemplate(): Template = CarTemplates.sites(nearest, chosen) { id ->
        pick(id)
        screenManager.pop()
    }
}
