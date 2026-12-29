package io.hookecho.HookEcho

import android.Manifest
import android.app.Application
import android.content.Context
import android.location.Location
import android.location.LocationManager
import io.hookecho.HookEcho.auto.carFix
import io.hookecho.HookEcho.wear.NwsAlerts
import io.hookecho.HookEcho.wear.lastPosition
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.net.URI

/** What site/src/pages/privacy.astro promises about the phone and the car. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = Application::class)
class LocationPrivacyTest {
    private val app: Application get() = RuntimeEnvironment.getApplication()

    private fun aFixExists() {
        val lm = app.getSystemService(Context.LOCATION_SERVICE) as LocationManager
        shadowOf(lm).setProviderEnabled(LocationManager.NETWORK_PROVIDER, true)
        shadowOf(lm).setLastKnownLocation(LocationManager.NETWORK_PROVIDER,
            Location(LocationManager.NETWORK_PROVIDER).apply { latitude = 35.33312; longitude = -97.27764; time = 1 })
    }

    /** Every automatic request starts from one of these two, so no position means no request. */
    @Test fun withoutThePermissionThereIsNoPositionToSend() {
        aFixExists()
        assertNull(ForecastWorker.phonePosition(app))
        assertNull(lastPosition(app))
        assertNull(carFix(app))
        shadowOf(app).grantPermissions(Manifest.permission.ACCESS_COARSE_LOCATION)
        assertArrayEquals(doubleArrayOf(35.33312, -97.27764), ForecastWorker.phonePosition(app)!!, 0.0)
        assertArrayEquals(doubleArrayOf(35.33312, -97.27764), lastPosition(app)!!, 0.0)
        // The car keeps the time of the fix, so an old one can be called old.
        val car = carFix(app, java.time.Instant.ofEpochMilli(1000))!!
        assertEquals(1L, car.at.toEpochMilli())
        assertEquals(35.33312, car.lat, 0.0)
    }

    /** A place chosen by hand is answered whatever the permission says. */
    @Test fun aChosenPlaceNeedsNoPermission() {
        val c = ForecastWorker.Config(watchLat = 35.3, watchLon = -97.3)
        assertArrayEquals(doubleArrayOf(35.3, -97.3), c.watchPosition()!!, 0.0)
        val at = Nws.pointUrl(35.33312, -97.27764)
        assertEquals("https://api.weather.gov/alerts/active?point=35.3331,-97.2776", at)
    }

    /** Four decimals: enough for a warning's edge, and api.weather.gov redirects anything longer. */
    @Test fun aPlaceGoesOnlyToTheWeatherServiceAndNoFinerThanDisclosed() {
        for (url in listOf(Nws.pointUrl(35.33312, -97.27764), Nws.placeUrl(35.33312, -97.27764),
            NwsAlerts.pointUrl(35.33312, -97.27764))) {
            assertEquals("api.weather.gov", URI(url).host)
            assertEquals(url, listOf("35.3331", "-97.2776"),
                Regex("""-?\d+\.\d+""").findAll(url).map { it.value }.toList())
        }
        val bg = org.json.JSONObject(ForecastWorker.request(35.33312, -97.27764, listOf("t2m")))
        assertEquals(35.333, bg.getDouble("lat"), 0.0)
        assertEquals(-97.278, bg.getDouble("lon"), 0.0)
    }
}
