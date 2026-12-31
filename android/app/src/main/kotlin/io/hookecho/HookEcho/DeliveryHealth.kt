package io.hookecho.HookEcho

import org.json.JSONArray
import org.json.JSONObject

/** Which schedule ran a check. */
enum class Scheduler(val label: String) {
    SERVICE("foreground service"),
    ALARM("backup alarm"),
    WORKER("backup worker"),
    MANUAL("manual check"),
}

/** Why a check could not answer for a place. */
enum class Failure(val label: String) {
    NETWORK("no answer from api.weather.gov"),
    SERVER("api.weather.gov refused the request"),
    BAD_REPLY("api.weather.gov sent an unreadable reply"),
    OUT_OF_TIME("the check ran out of time"),
    /** A definite answer about the place, not a fault: it is not retried any sooner. */
    OUTSIDE("outside the area api.weather.gov covers"),
    SETTINGS("the saved locations could not be read"),
    START_REFUSED("Android refused to start the background service"),
    INTERNAL("the check stopped unexpectedly"),
}

/**
 * The delivery-health record: what background alerting last managed to do, kept on the phone and
 * sent nowhere.
 *
 * A place is *verified* only when every request that covers it was answered in one pass. "No
 * alerts" from a pass that failed is not an answer, and the old record could not tell the two
 * apart. Places are keyed by geometry ([Nws.Watch.key]), so moving a marker or changing its radius
 * starts it again at "not checked yet" instead of inheriting the old spot's result.
 *
 * Immutable and free of Android types, so it is tested on the JVM (`DeliveryHealthTest`).
 */
data class DeliveryHealth(
    val places: Map<String, Place> = emptyMap(),
    /** The last pass that finished, whatever its outcome. */
    val lastRunAt: Long = 0,
    val lastRunBy: Scheduler? = null,
    val failure: Failure? = null,
    val failedAt: Long = 0,
    val failedBy: Scheduler? = null,
    /** Passes in a row with a failure; 0 after a clean one. */
    val failuresInARow: Int = 0,
    /** When Android 15's foreground-service time limit last ended the service. */
    val timedOutAt: Long = 0,
    /** When the running service checks next; meaningless once it is gone. */
    val serviceNextAt: Long = 0,
) {
    data class Place(
        val name: String,
        val verifiedAt: Long = 0,
        val failure: Failure? = null,
        val failedAt: Long = 0,
    )

    /** Fold one pass in. Places that are no longer watched are forgotten. */
    fun after(pass: AlertPass.Outcome, by: Scheduler, now: Long): DeliveryHealth {
        val next = LinkedHashMap<String, Place>()
        for (w in pass.watched) {
            val old = places[w.key] ?: Place(w.name)
            val why = pass.failures[w.key]
            next[w.key] = when {
                w.key in pass.verified -> old.copy(name = w.name, verifiedAt = now, failure = null, failedAt = 0)
                why != null -> old.copy(name = w.name, failure = why, failedAt = now)
                else -> old.copy(name = w.name)
            }
        }
        val why = pass.failure
        return copy(
            places = if (why == Failure.SETTINGS) places else next,
            lastRunAt = now,
            lastRunBy = by,
            failure = why ?: failure,
            failedAt = if (why != null) now else failedAt,
            failedBy = if (why != null) by else failedBy,
            failuresInARow = if (why != null) failuresInARow + 1 else 0,
        )
    }

    /** A failure outside a pass, such as a refused service start. */
    fun failed(why: Failure, by: Scheduler, now: Long) = copy(failure = why, failedAt = now, failedBy = by)

    /** Whether every place in [watched] was verified in the last [withinMs]. */
    fun fresh(watched: List<Nws.Watch>, now: Long, withinMs: Long): Boolean =
        watched.isNotEmpty() && watched.all { w ->
            val at = places[w.key]?.verifiedAt ?: 0
            at > 0 && now - at in 0..withinMs
        }

    /** Places the service covers that nothing has verified for [STALE_MS], or ever. */
    fun stale(now: Long): List<Place> = places.values.filter {
        it.failure != Failure.OUTSIDE && now - it.verifiedAt !in -1_000..STALE_MS
    }

    fun json(): String = JSONObject().apply {
        put("last_run_at", lastRunAt)
        put("last_run_by", lastRunBy?.name ?: "")
        put("failure", failure?.name ?: "")
        put("failed_at", failedAt)
        put("failed_by", failedBy?.name ?: "")
        put("failures", failuresInARow)
        put("timed_out_at", timedOutAt)
        put("service_next_at", serviceNextAt)
        put("places", JSONArray().apply {
            for ((k, p) in places) put(JSONObject().apply {
                put("key", k)
                put("name", p.name)
                put("verified_at", p.verifiedAt)
                put("failure", p.failure?.name ?: "")
                put("failed_at", p.failedAt)
            })
        })
    }.toString()

    companion object {
        /** Three checks missed on the slowest schedule. */
        const val STALE_MS = 45 * 60_000L

        /** An unreadable or missing record is an empty one: nothing verified yet. */
        fun parse(text: String?): DeliveryHealth = runCatching {
            val o = JSONObject(text!!)
            val places = LinkedHashMap<String, Place>()
            val a = o.optJSONArray("places") ?: JSONArray()
            for (i in 0 until a.length()) {
                val p = a.getJSONObject(i)
                places[p.getString("key")] = Place(
                    p.optString("name"), p.optLong("verified_at"),
                    failure(p.optString("failure")), p.optLong("failed_at"),
                )
            }
            DeliveryHealth(
                places, o.optLong("last_run_at"), scheduler(o.optString("last_run_by")),
                failure(o.optString("failure")), o.optLong("failed_at"), scheduler(o.optString("failed_by")),
                o.optInt("failures"), o.optLong("timed_out_at"), o.optLong("service_next_at"),
            )
        }.getOrDefault(DeliveryHealth())

        private fun failure(s: String) = Failure.entries.find { it.name == s }
        private fun scheduler(s: String) = Scheduler.entries.find { it.name == s }

        /**
         * How long the service waits before its next check. A failed check is retried after a
         * minute, then two, then four, up to the normal cadence: five minutes offline is five
         * minutes in which a warning could have been issued.
         */
        fun serviceWaitMs(hot: Boolean, saver: Boolean, failuresInARow: Int): Long {
            val calm = if (saver) 900_000L else 300_000L
            return when {
                hot -> 60_000L
                failuresInARow > 0 -> minOf(calm, 60_000L shl (failuresInARow - 1).coerceAtMost(4))
                else -> calm
            }
        }
    }
}

/** What the phone currently allows, read fresh each time because the user can change it any time. */
data class DeliveryAccess(
    val notifications: Boolean = true,
    /** Alert channels the user has switched off, by their visible name. */
    val blockedChannels: List<String> = emptyList(),
    val exactAlarms: Boolean = true,
    val batteryExempt: Boolean = true,
    /** Android's own "restricted" battery setting for the app. */
    val backgroundRestricted: Boolean = false,
    /** Data Saver is on and the app is not on its exception list. */
    val dataSaver: Boolean = false,
) {
    /** What is missing, most serious first. */
    fun missing(): List<String> = buildList {
        if (!notifications) add("Notifications are off, so no alert can be shown.")
        if (blockedChannels.isNotEmpty()) add("Switched off: " + blockedChannels.joinToString() + ".")
        if (backgroundRestricted) add("Background use is restricted, so checks stop when the app closes.")
        if (dataSaver) add("Data Saver blocks background checks on mobile data.")
        if (!exactAlarms) add("Exact alarms are off, so backup checks can run late.")
        if (!batteryExempt) add("Battery optimisation is on, so backup checks can be delayed.")
    }
}

/** The record in words, for the status notification and [AlertHealthActivity]. */
object DeliveryText {
    data class Now(
        val enabled: Boolean,
        val serviceAlive: Boolean,
        val access: DeliveryAccess,
        /** The armed backup alarm, 0 for none. */
        val alarmAt: Long,
        val now: Long,
    )

    /** Which schedule is carrying the checks at the moment. */
    fun scheduler(n: Now): String = when {
        !n.enabled -> "Off"
        n.serviceAlive -> "Foreground service"
        n.alarmAt > 0 && n.access.exactAlarms -> "Backup alarm, exact"
        n.alarmAt > 0 -> "Backup alarm, on Android's schedule"
        else -> "Backup worker, about every 15 minutes"
    }

    /** When the next check may run, or null when nothing is known to be scheduled. */
    fun nextAt(h: DeliveryHealth, n: Now): Long? = when {
        !n.enabled -> null
        n.serviceAlive && h.serviceNextAt > 0 -> h.serviceNextAt
        n.alarmAt > 0 -> n.alarmAt
        else -> null
    }

    fun ago(at: Long, now: Long): String {
        // A clock set backwards leaves times in the future, which say nothing about age.
        if (at <= 0 || at > now + 1_000) return "at an unknown time"
        val s = (now - at).coerceAtLeast(0) / 1000
        return when {
            s < 60 -> "just now"
            s < 3600 -> "${s / 60} min ago"
            s < 48 * 3600 -> "${s / 3600} h ${s / 60 % 60} min ago"
            else -> "${s / 86400} days ago"
        }
    }

    /** One line for the service's own notification. */
    fun summary(h: DeliveryHealth, clock: (Long) -> String): String {
        val total = h.places.size
        if (total == 0) return "No saved locations to check"
        val bad = h.places.values.filter { it.failure != null || it.verifiedAt == 0L }
        val oldest = h.places.values.minOf { it.verifiedAt }
        return when {
            bad.isEmpty() -> (if (total == 1) "1 location" else "$total locations") + " checked at ${clock(oldest)}"
            else -> "${bad.size} of $total locations not checked" +
                (bad.firstNotNullOfOrNull { it.failure }?.let { ": ${it.label}" } ?: " yet")
        }
    }

    /**
     * What to say when checks keep failing and a place has gone unverified, as title and text;
     * null while coverage holds. Quiet about alerts, so it must not read as "all clear".
     */
    fun lost(h: DeliveryHealth, now: Long, clock: (Long) -> String): Pair<String, String>? {
        val stale = h.stale(now)
        if (h.failuresInARow < 2 || stale.isEmpty()) return null
        val oldest = stale.minOf { it.verifiedAt }
        return "HookEcho cannot check ${stale.size} of ${h.places.size} locations" to
            stale.joinToString { it.name } + (if (oldest == 0L) ": not checked yet" else ": last checked at ${clock(oldest)}") +
            (h.failure?.let { ", ${it.label}" } ?: "") + ". A warning there would not be shown."
    }

    /** The whole record, as heading/body pairs. */
    fun sections(h: DeliveryHealth, n: Now): List<Pair<String, String>> = buildList {
        val next = nextAt(h, n)
        add("Now" to buildString {
            append("Schedule: ").append(scheduler(n))
            if (n.enabled) {
                append("\nNext check: ").append(
                    when {
                        next == null -> "not known"
                        next < n.now - 120_000 -> "overdue by ${(n.now - next) / 60_000} min"
                        next <= n.now -> "due now"
                        else -> "within ${(next - n.now + 59_999) / 60_000} min"
                    }
                )
            }
            append("\nLast check: ")
            if (h.lastRunAt == 0L) append("none yet") else {
                append(ago(h.lastRunAt, n.now)).append(", by the ").append(h.lastRunBy?.label ?: "app")
            }
        })
        val stale = h.stale(n.now)
        val missing = if (!n.enabled) emptyList() else n.access.missing() +
            if (stale.isEmpty()) emptyList() else
                listOf("Out of date: ${stale.joinToString { it.name }}. A warning there may not have been shown.")
        if (missing.isNotEmpty()) add("Needs attention" to missing.joinToString("\n"))
        add("Locations" to if (h.places.isEmpty()) "Nothing checked yet." else h.places.values.joinToString("\n") { p ->
            p.name + ": " + (if (p.verifiedAt == 0L) "not verified yet" else "verified " + ago(p.verifiedAt, n.now)) +
                (p.failure?.let { if (it == Failure.OUTSIDE) ". " + it.label.replaceFirstChar { c -> c.uppercase() }
                    else ". Last try failed ${ago(p.failedAt, n.now)}: ${it.label}"
                } ?: "")
        })
        add("Last failure" to (h.failure?.let { f ->
            "${f.label.replaceFirstChar { c -> c.uppercase() }}, ${ago(h.failedAt, n.now)}" +
                (h.failedBy?.let { " (${it.label})" } ?: "") +
                if (h.failuresInARow > 1) "\n${h.failuresInARow} checks in a row have failed." else ""
        } ?: "None recorded."))
        add("Android's time limit" to if (h.timedOutAt == 0L) "Not reached." else
            "Android ended the background service ${ago(h.timedOutAt, n.now)}. " +
                if (n.serviceAlive) "It is running again." else "Backup checks continue. Opening HookEcho restarts it.")
    }
}
