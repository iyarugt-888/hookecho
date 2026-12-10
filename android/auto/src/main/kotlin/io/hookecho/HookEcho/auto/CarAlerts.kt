package io.hookecho.HookEcho.auto

import io.hookecho.HookEcho.wear.Alert
import io.hookecho.HookEcho.wear.NwsAlerts
import java.time.Instant

/** One active NWS alert, as the car lists it (the shared [Alert] from `:lite`). */
typealias CarAlert = Alert

/** The car's view of [NwsAlerts]: the alerts at the car's position, most severe first. */
object CarAlerts {
    fun url(lat: Double, lon: Double) = NwsAlerts.pointUrl(lat, lon)
    fun parse(json: String): List<CarAlert> = NwsAlerts.parse(json)
    fun rank(alerts: List<CarAlert>): List<CarAlert> = NwsAlerts.rank(alerts)
    fun severityRank(s: String) = NwsAlerts.severityRank(s)
    fun remaining(expires: Instant?, now: Instant): String = NwsAlerts.remaining(expires, now)

    /** Blocking fetch; null when offline or refused. */
    fun fetch(lat: Double, lon: Double): List<CarAlert>? = NwsAlerts.fetch(url(lat, lon))
}
