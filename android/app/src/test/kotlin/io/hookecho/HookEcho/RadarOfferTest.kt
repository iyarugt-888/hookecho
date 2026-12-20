package io.hookecho.HookEcho

import org.junit.Assert.*
import org.junit.Test

class RadarOfferTest {
    private val now = 1700000000000L
    private val view = RadarOffer("KTLX", 35.0, -97.0, 8.0, "VEL", 1, 1699999999L, now)

    @Test fun gaugeRoundTrip() {
        val g = view.copy(gauge="ACRT2")
        assertEquals(g, RadarOffer.parse(g.json(), now))
        assertTrue(g.link().contains(",gauge:ACRT2,"))
        assertNull(RadarOffer.parse(g.copy(gauge="ACRT2,VEL").json(), now))
    }

    @Test fun archiveAndProduct() {
        assertEquals(view, RadarOffer.parse(view.json(), now))
        assertEquals("hookecho://goto/KTLX,-97.0,35.0,8.0,2023-11-14T22:13:19Z,VEL,1", view.link())
        assertFalse(view.link("VIL").contains("VIL"))
    }

    @Test fun rejectExpiredAndInvalidOffers() {
        assertNull(RadarOffer.parse(view.json(), now + 600001))
        assertNull(RadarOffer.parse(view.copy(site="KTLX,1").json(), now))
        assertNull(RadarOffer.parse(view.copy(lat=95.0).json(), now))
        assertNull(RadarOffer.parse(view.copy(archive=now).json(), now))
        assertNull(RadarOffer.parse(view.copy(product="unknown").json(), now))
        assertNull(RadarOffer.parse("x".repeat(1025), now))
    }

    @Test fun pausedPhonePreservesVolumeTime() {
        val text = """{"v":1,"site":"KTLX","volume_time_utc":"2023-11-14T22:13:19+00:00","view":{"product":"VEL","lat":35,"lon":-97,"live":false}}"""
        val relay = RadarOffer.fromRelay(text, now)!!
        assertEquals(view.copy(zoom=null, tilt=null), RadarOffer.parse(relay.json(), now))
        assertEquals(0L, RadarOffer.fromRelay(text.replace("false","true"),now)!!.archive)
    }
}
