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

class StormOfferTest {
    private val now = 1700000000000L
    private val point = io.hookecho.HookEcho.wear.TrackPoint(15, 35.1, -96.9)
    private val storm = io.hookecho.HookEcho.wear.StormCell("T3", 35.0, -97.0, 47f, 38f, listOf(point))
    private val offer = RadarOffer("KTLX", storm.lat, storm.lon, 9.0, "REF", 0, now / 1000 - 300, now, storm = storm)

    @Test fun trackRoundTripAndCompatibility() {
        assertEquals(offer, RadarOffer.parse(offer.json(), now))
        assertTrue(offer.json().toByteArray().size < 1024)
        assertNull(RadarOffer.parse(org.json.JSONObject(offer.json()).put("v",1).toString(), now))
        assertNull(RadarOffer.parse(offer.copy(gauge="ACRT2").json(), now))
        assertNull(RadarOffer.parse(offer.copy(archive=0).json(), now))
        assertNull(RadarOffer.parse(offer.json(), now+600001))
    }

    @Test fun invalidOrUnorderedForecast() {
        for (bad in listOf(storm.copy(id="../A"), storm.copy(speedKt=-1f),
            storm.copy(track=listOf(point, point)), storm.copy(track=listOf(point.copy(lat=92.0))),
            storm.copy(track=listOf(point.copy(minutes=75))))) {
            assertNull(RadarOffer.parse(offer.copy(storm=bad).json(), now))
        }
    }
}
