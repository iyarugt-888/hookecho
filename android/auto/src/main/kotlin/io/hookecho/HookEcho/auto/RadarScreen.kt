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
import androidx.lifecycle.LifecycleOwner
import io.hookecho.HookEcho.wear.Product
import io.hookecho.HookEcho.wear.Radar
import io.hookecho.HookEcho.wear.Site
import io.hookecho.HookEcho.wear.Sites
import io.hookecho.HookEcho.wear.StormCells
import io.hookecho.HookEcho.wear.View
import io.hookecho.HookEcho.wear.lastPosition
import io.hookecho.HookEcho.wear.loadSites
import java.time.Instant
import java.util.concurrent.Executors

/**
 * The car's one radar screen. Every [REFRESH_MS] it reads the phone's last position (no Play
 * Services), picks the nearest site unless the driver chose one, fetches the newest scan, works
 * out the strongest echo within 15 km of the car and fetches the NWS alerts for that point.
 */
class RadarScreen(carContext: CarContext) : Screen(carContext), CarActions {
    private val prefs = carContext.getSharedPreferences("car", Context.MODE_PRIVATE)
    private val sites: List<Site> by lazy { runCatching { loadSites(carContext) }.getOrDefault(emptyList()) }
    private val radar: Radar? = runCatching { Radar() }.getOrNull()
    private val io = Executors.newSingleThreadExecutor { Thread(it, "hookecho-car-io") }
    private val main = Handler(Looper.getMainLooper())
    private val mapAllowed = carContext.carAppApiLevel >= 7

    @Volatile private var model = CarModel(
        site = null,
        product = Product.saved(prefs.getString("product", null), prefs.getBoolean("velocity", false)),
        view = View(35.333, -97.278, CarModel.DEFAULT_ZOOM),
        problem = if (radar == null) "The radar library is missing from this build" else null,
        loading = radar != null,
    )

    private val surface: CarMapSurface? = radar?.let { r ->
        CarMapSurface(r, { model }) { change ->
            val s = surfaceSize()
            update(model.change(s.first, s.second), radarChanged = true, redrawTemplate = false)
        }
    }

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
            main.postDelayed(this, REFRESH_MS)
        }
    }

    init {
        lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onCreate(owner: LifecycleOwner) {
                if (mapAllowed && surface != null) carContext.getCarService(androidx.car.app.AppManager::class.java).setSurfaceCallback(surface)
            }

            override fun onStart(owner: LifecycleOwner) {
                main.post(tick)
            }

            override fun onStop(owner: LifecycleOwner) {
                main.removeCallbacks(tick)
            }

            override fun onDestroy(owner: LifecycleOwner) {
                io.shutdownNow()
                surface?.close()
                radar?.close()
            }
        })
    }

    override fun onGetTemplate(): Template = CarTemplates.radar(model, Instant.now(), icons, this, mapAllowed)

    private fun icon(id: Int) = CarIcon.Builder(IconCompat.createWithResource(carContext, id)).build()

    private fun surfaceSize(): Pair<Int, Int> = (surface?.width ?: 0) to (surface?.height ?: 0)

    private fun update(next: CarModel, radarChanged: Boolean, redrawTemplate: Boolean = true) {
        model = next
        surface?.requestDraw(radarChanged)
        if (redrawTemplate) main.post { invalidate() }
    }

    override fun zoomIn() = update(model.zoomIn(), radarChanged = true, redrawTemplate = false)
    override fun zoomOut() = update(model.zoomOut(), radarChanged = true, redrawTemplate = false)
    override fun recentre() = update(model.recentre(), radarChanged = true, redrawTemplate = false)
    override fun refresh() {
        val r = radar ?: return
        io.execute { load(r) }
    }

    override fun toggleProduct() {
        val next = model.product.next()
        prefs.edit().putString("product", next.name).apply()
        update(model.copy(product = next, scan = null, strongest = null, loading = true), radarChanged = true)
        refresh()
    }

    override fun openAlerts() {
        screenManager.push(AlertsScreen(carContext) { model.alerts })
    }

    override fun openSites() {
        val p = model.position ?: model.site?.let { doubleArrayOf(it.lat, it.lon) } ?: return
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

    /** One refresh, on [io]. */
    private fun load(r: Radar) {
        val position = lastPosition(carContext)
        val chosen = prefs.getString("site", null)
        val site = sites.firstOrNull { it.id == chosen }
            ?: position?.let { Sites.nearest(sites, it[0], it[1], 1).firstOrNull() }
            ?: model.site
            ?: sites.firstOrNull { it.id == "KTLX" }
        if (site == null) {
            update(model.copy(loading = false, problem = "No radar sites in this build"), radarChanged = false)
            return
        }
        r.load(site, model.product, 1)
        val home = position ?: doubleArrayOf(site.lat, site.lon)
        val strongest = r.strongestNear(home[0], home[1], CarModel.NEAR_KM)
        val alerts = position?.let { CarAlerts.fetch(it[0], it[1]) } ?: model.alerts.takeIf { position != null }
        // Storm cells: a few kB; keep the last ones for this site when a fetch fails.
        val storms = StormCells.fetch(site.id) ?: model.storms.takeIf { model.site == site }
        var next = model.copy(
            site = site,
            position = position,
            storms = storms,
            scan = r.newestScan(),
            strongest = strongest,
            alerts = alerts,
            problem = r.problem,
            loading = false,
        )
        if (next.following || model.site == null) next = next.recentre()
        update(next, radarChanged = true)
    }

    companion object {
        const val REFRESH_MS = 120_000L
    }
}

/** The alerts list, then one alert. */
class AlertsScreen(carContext: CarContext, private val alerts: () -> List<CarAlert>?) : Screen(carContext) {
    override fun onGetTemplate(): Template = CarTemplates.alerts(alerts(), Instant.now()) { a ->
        screenManager.push(AlertScreen(carContext, a))
    }
}

class AlertScreen(carContext: CarContext, private val alert: CarAlert) : Screen(carContext) {
    override fun onGetTemplate(): Template = CarTemplates.alert(alert, Instant.now())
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
