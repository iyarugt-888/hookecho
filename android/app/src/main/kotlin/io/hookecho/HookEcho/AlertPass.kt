package io.hookecho.HookEcho

import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException

/**
 * One check of every watched place, from request to notification, with nothing of Android in it.
 *
 * [AlertService], [AlertAlarm] and [AlertWorker] all come through here under one lock
 * ([AlertPoll]), so overlapping schedules cannot each announce the same alert. The rules, each
 * tested in `AlertPassTest`:
 *
 *  - An alert is announced once per alert ID. A place it newly reaches updates that notification
 *    without sounding again.
 *  - An official update has its own ID and is announced, in the notification of the alert it
 *    replaces (`references`). When the message in between was missed, the VTEC event number
 *    finds that notification instead.
 *  - A message some later one has replaced is never announced, whichever order they arrive in.
 *  - A cancellation is announced where the alert was. An alert that simply leaves the active list
 *    is relabelled, silently, after two verified passes agree it is gone.
 *  - An answer for a place that was moved, resized or deleted while the request was in flight is
 *    dropped.
 *  - An alert that could not be shown is not marked as delivered, so it appears once the
 *    permission is granted.
 *  - A failed request never counts as "no alerts".
 *  - A reboot clears the notifications of alerts still in effect. They are put back, silently.
 */
class AlertPass(
    private val http: Nws.Http,
    /** The places watched right now. Re-read before anything is announced. */
    private val places: () -> List<Nws.Watch>,
    private val states: Nws.StateCache,
    private val sink: Sink,
    private val quiet: Boolean,
    /** Whether alerting is still switched on. */
    private val wanted: () -> Boolean,
    private val clock: () -> Long,
    /** The phone restarted since the last clean pass, so nothing announced is on screen. */
    private val restore: Boolean = false,
) {
    interface Sink {
        /**
         * Show [post]. False when the phone would not display it. [sound] is false when only the
         * wording changed.
         */
        fun show(post: Post, sound: Boolean): Boolean

        /**
         * Reword the notification in [post]'s slot, silently, if it is still on screen. [ended]
         * says the alert is no longer in effect.
         */
        fun revise(post: Post, ended: Boolean)
    }

    data class Post(
        val slot: Int,
        val event: String,
        val headline: String,
        val tier: Int,
        val names: List<String>,
        val lat: Double,
        val lon: Double,
        val cancelled: Boolean,
        val expiresAt: Long? = null,
    )

    /** What one pass learned. */
    data class Outcome(
        val watched: List<Nws.Watch>,
        val verified: Set<String>,
        val failures: Map<String, Failure>,
        val hot: Boolean,
        /** The pass's own failure: the first thing that went wrong, or null. */
        val failure: Failure?,
    )

    private class Stop(val why: Failure) : Exception()

    private val started = clock()
    private var ioFailures = 0
    private var firstFailure: Failure? = null
    private var hot = false

    /** Every alert ID the service listed in this pass, and those its later messages replace. */
    private val listed = HashSet<String>()
    private val superseded = HashSet<String>()

    private fun note(alerts: Collection<Nws.Alert>) = alerts.forEach {
        listed.add(it.id)
        superseded.addAll(it.replaces - it.id)
    }

    /** Run against [log], which is updated in place. The caller saves it. */
    fun run(log: DeliveredLog, lastVerified: (String) -> Long = { 0 }): Outcome {
        val watched = try {
            places()
        } catch (e: Exception) {
            return Outcome(emptyList(), emptySet(), emptyMap(), false, Failure.SETTINGS)
        }
        val failures = LinkedHashMap<String, Failure>()
        val active = HashMap<String, MutableSet<String>>() // alert ID to the places it covers
        fun fail(w: Nws.Watch, why: Failure) {
            failures.putIfAbsent(w.key, why)
            if (firstFailure == null) firstFailure = why
        }

        // Polygons first: one or two requests that answer for every place at once, so a slow or
        // cut-off pass has asked the most useful question before it runs out of time.
        val state = HashMap<String, Set<String>>()
        for (w in watched) {
            try {
                state[w.key] = setOfNotNull(stateAt(w.lat, w.lon)) +
                    w.samples.mapNotNull { states.get(it[0], it[1]) }
            } catch (e: Stop) {
                fail(w, e.why)
            }
        }
        val areas = state.values.flatten().toSortedSet()
        if (areas.isNotEmpty()) {
            try {
                val hits = LinkedHashMap<Nws.Alert, MutableList<Nws.Watch>>()
                val body = get(Nws.areaUrl(areas))
                val polygons = Nws.parsePolygons(body)
                note(polygons.map { it.alert })
                for (pa in polygons) {
                    for (w in watched) {
                        if (pa.rings.any { Nws.covers(w, it) }) hits.getOrPut(pa.alert) { ArrayList() }.add(w)
                    }
                }
                for ((a, ws) in hits) deliver(log, a, ws, active)
                // What could be read is delivered; the rest is not an all-clear.
                if (!Nws.complete(body)) throw org.json.JSONException("unreadable entry")
            } catch (e: Exception) {
                val why = reason(e)
                for (w in watched) if (state[w.key]?.isNotEmpty() == true) fail(w, why)
            }
        }

        // Longest-unverified first, so a pass that keeps running out of time does not keep
        // leaving out the same place.
        for (w in watched.sortedBy { lastVerified(it.key) }) {
            try {
                val hits = LinkedHashMap<String, Nws.Alert>()
                try {
                    var answered = 0
                    var complete = true
                    for (p in w.samples) {
                        val body = try {
                            get(Nws.pointUrl(p[0], p[1]))
                        } catch (e: Nws.HttpStatus) {
                            // How the service answers for a point it does not cover, which a rim
                            // point across the border can be when the place itself is not.
                            if (e.code == 400 || e.code == 404) continue
                            throw e
                        }
                        answered += 1
                        for (a in Nws.parseAlerts(body)) hits[a.id] = a
                        complete = complete && Nws.complete(body)
                    }
                    if (answered == 0) failures.putIfAbsent(w.key, Failure.OUTSIDE)
                    if (!complete) fail(w, Failure.BAD_REPLY)
                } finally {
                    // What the answered samples found stands, whatever the next one did.
                    note(hits.values)
                    for (a in hits.values) deliver(log, a, listOf(w), active)
                }
            } catch (e: Exception) {
                fail(w, reason(e))
            }
        }

        val current = runCatching { places() }.getOrNull()
        val keys = current?.mapTo(HashSet()) { it.key } ?: emptySet()
        val verified = watched.map { it.key }.filterTo(LinkedHashSet()) { it !in failures && it in keys }
        if (wanted()) retire(log, active, verified, keys)

        // A watch circle can reach into the next state. Look up the rim's states with whatever
        // time is left; they are cached, and the next pass asks for those states too.
        if (failures.isEmpty()) runCatching {
            for (w in watched) for (p in w.samples.drop(1)) {
                if (!states.missed(p[0], p[1]) && stateAt(p[0], p[1]) == null) states.miss(p[0], p[1])
            }
        }
        log.trim()
        return Outcome(
            current ?: watched, verified, failures.filterKeys { it in keys }, hot, firstFailure,
        )
    }

    private fun deliver(
        log: DeliveredLog,
        a: Nws.Alert,
        reached: List<Nws.Watch>,
        active: HashMap<String, MutableSet<String>>,
    ) {
        if (!wanted() || a.expiredAt(clock())) return
        val now = runCatching { places() }.getOrNull()?.associateBy { it.key } ?: return
        val covers = reached.mapNotNull { now[it.key] }
        if (covers.isEmpty()) return
        val known = log.entries[a.id]
        // A lagging endpoint cannot reclaim the notification from its replacement.
        if (known?.moved == true || a.id in superseded) return
        active.getOrPut(a.id) { HashSet() }.addAll(covers.map { it.key })
        if (a.tier >= Nws.TIER_WARNING && !a.cancelled) hot = true

        val before = a.replaces.mapNotNull { log.entries[it] }.ifEmpty { listOfNotNull(predecessor(log, a, covers)) }
        // Also the ones never seen: a slower endpoint may still offer them after this one.
        for (id in a.replaces) log.entries.getOrPut(id) {
            DeliveredLog.Entry(id, id.hashCode(), lastSeen = clock(), moved = true)
        }
        val added = covers.filter { known == null || (!known.everywhere && it.key !in known.places) }
        if (known != null && added.isEmpty() && !known.ended) {
            known.track = a.track
            if (restore && known.shown && !known.everywhere && !a.cancelled) {
                sink.show(Post(known.slot, a.event, a.headline, a.tier, known.names,
                    known.lat, known.lon, false, a.expiresAt), sound = false)
                known.expiresAt = a.expiresAt
            }
            // Also migrate a still-visible notification from a pre-expiry delivery log.
            if (a.expiresAt != null && known.expiresAt != a.expiresAt && !a.cancelled) {
                if (known.shown && !known.everywhere) {
                    sink.revise(Post(known.slot, a.event, a.headline, a.tier, known.names,
                        known.lat, known.lon, false, a.expiresAt), ended = false)
                }
                known.expiresAt = a.expiresAt
            }
            known.lastSeen = clock()
            known.misses = 0
            return
        }
        if (known == null && a.cancelled && before.none { it.shown }) {
            // Nothing was announced, so there is nothing to call off.
            log.entries[a.id] = DeliveredLog.Entry(a.id, a.id.hashCode(), lastSeen = clock(), cancelled = true)
            return
        }
        val slot = known?.slot ?: before.firstOrNull { !it.moved }?.slot ?: a.id.hashCode()
        val names = ((known?.names ?: emptyList()) + added.map { it.name }).distinct()
        val post = Post(slot, a.event, a.headline, a.tier, names, covers[0].lat, covers[0].lon, a.cancelled,
            if (a.cancelled) null else a.expiresAt ?: known?.expiresAt)
        // Quiet hours silence everything below the emergency tier. The alert still counts as
        // delivered, so it does not sound the moment the window ends.
        val loud = !quiet || a.tier >= Nws.TIER_EMERGENCY
        val replacing = before.any { it.slot == slot && it.shown }
        val show = when {
            // Back in the active list after it was relabelled: put the wording back.
            known != null && added.isEmpty() -> { sink.revise(post, ended = false); known.shown }
            known != null -> known.shown && (sink.show(post, sound = false) || return)
            loud -> sink.show(post, sound = true) || return
            // An update during quiet hours still corrects what is already on screen.
            replacing -> { sink.revise(post, ended = false); true }
            else -> false
        }
        if (show) before.filter { it.slot == slot }.forEach { it.moved = true }
        log.entries[a.id] = DeliveredLog.Entry(
            a.id, slot, a.event, a.headline, a.tier, names,
            (known?.places ?: emptySet()) + added.map { it.key },
            covers[0].lat, covers[0].lon, clock(),
            shown = show, cancelled = a.cancelled, everywhere = known?.everywhere ?: false,
            expiresAt = post.expiresAt, track = a.track,
        )
    }

    /**
     * The announced alert [a] carries on when its `references` name only messages that were
     * missed, as after a spell offline. Two parts of one event share a VTEC number while both are
     * in effect, so an alert the service still lists is never taken for a predecessor.
     */
    private fun predecessor(log: DeliveredLog, a: Nws.Alert, covers: List<Nws.Watch>): DeliveredLog.Entry? {
        if (a.track == null || a.id in log.entries) return null
        return log.entries.values.filter { e ->
            e.track == a.track && e.shown && !e.moved && !e.ended && !e.cancelled && e.id !in listed &&
                covers.any { it.key in e.places }
        }.maxByOrNull { it.lastSeen }
    }

    /** Relabel announced alerts that every place they covered now says are gone. */
    private fun retire(
        log: DeliveredLog,
        active: Map<String, Set<String>>,
        verified: Set<String>,
        watched: Set<String>,
    ) {
        for (e in log.entries.values) {
            if (e.id in active || !e.shown || e.ended || e.moved || e.cancelled) continue
            val still = e.places.filter { it in watched }
            if (still.isEmpty() || still.any { it !in verified }) continue
            // One answer without it can be one stale server among several; ask again first.
            e.misses += 1
            if (e.misses < 2) continue
            e.ended = true
            sink.revise(Post(e.slot, e.event, e.headline, e.tier, e.names, e.lat, e.lon, cancelled = false), ended = true)
        }
    }

    private fun stateAt(lat: Double, lon: Double): String? {
        states.get(lat, lon)?.let { return it }
        return try {
            Nws.parseState(get(Nws.placeUrl(lat, lon)))?.also { states.put(lat, lon, it) }
        } catch (e: Nws.HttpStatus) {
            // How the service answers for a point outside its area.
            if (e.code == 400 || e.code == 404) return null
            throw Stop(reason(e))
        } catch (e: Exception) {
            throw Stop(reason(e))
        }
    }

    private fun get(url: String): String {
        if (!wanted()) throw Stop(Failure.INTERNAL)
        // Two dropped connections in a row to one host means the network is gone. Waiting out a
        // timeout for each remaining place would only hold the CPU awake.
        if (ioFailures >= 2) throw Stop(Failure.NETWORK)
        val left = LIMIT_MS - (clock() - started)
        if (left < 1_000) throw Stop(Failure.OUT_OF_TIME)
        return try {
            http.get(url, left).also { ioFailures = 0 }
        } catch (e: Nws.HttpStatus) {
            ioFailures = 0
            throw e
        } catch (e: IOException) {
            ioFailures += 1
            throw e
        }
    }

    private fun reason(e: Exception): Failure = when (e) {
        is Stop -> e.why
        is Nws.HttpStatus -> Failure.SERVER
        is IOException -> Failure.NETWORK
        is org.json.JSONException -> Failure.BAD_REPLY
        else -> Failure.INTERNAL
    }

    companion object {
        /**
         * How long a pass may spend asking. Android allows a background broadcast 60 seconds, and
         * the wake lock is held for the same.
         */
        const val LIMIT_MS = 45_000L
    }
}

/**
 * Alerts already dealt with, and which notification each one is in. Kept across restarts: a
 * record in memory alone announced everything again whenever the process was recreated.
 */
class DeliveredLog(val entries: LinkedHashMap<String, Entry> = LinkedHashMap()) {
    class Entry(
        val id: String,
        val slot: Int,
        val event: String = "",
        val headline: String = "",
        val tier: Int = 0,
        val names: List<String> = emptyList(),
        val places: Set<String> = emptySet(),
        val lat: Double = 0.0,
        val lon: Double = 0.0,
        var lastSeen: Long = 0,
        /** Announced, as opposed to held back by quiet hours. */
        val shown: Boolean = false,
        val cancelled: Boolean = false,
        /** Carried over from the old ID-only list, which did not say which place. */
        val everywhere: Boolean = false,
        /** Its notification now holds an official update. */
        var moved: Boolean = false,
        var ended: Boolean = false,
        var misses: Int = 0,
        var expiresAt: Long? = null,
        /** [Nws.Alert.track]. */
        var track: String? = null,
    )

    /**
     * Forget the longest-gone entries over the cap. By when each was last active, not by when it
     * arrived: a long-lived warning at the front of a busy day must not be announced twice.
     */
    fun trim(cap: Int = 200) {
        if (entries.size <= cap) return
        val newest = entries.values.maxOf { it.lastSeen }
        entries.values.filter { it.lastSeen < newest - 3_600_000 }.sortedBy { it.lastSeen }
            .take(entries.size - cap).forEach { entries.remove(it.id) }
    }

    fun json(): String = JSONArray().apply {
        for (e in entries.values) put(JSONObject().apply {
            put("id", e.id); put("slot", e.slot); put("event", e.event); put("headline", e.headline)
            put("tier", e.tier); put("names", JSONArray(e.names)); put("places", JSONArray(e.places))
            put("lat", e.lat); put("lon", e.lon); put("seen", e.lastSeen); put("shown", e.shown)
            put("cancelled", e.cancelled); put("everywhere", e.everywhere); put("moved", e.moved)
            put("ended", e.ended); put("misses", e.misses)
            e.expiresAt?.let { put("expiresAt", it) }
            e.track?.let { put("track", it) }
        })
    }.toString()

    companion object {
        /** [legacy] is the old newline-separated ID list, used only when there is no new record. */
        fun parse(text: String?, legacy: String?, now: Long): DeliveredLog {
            val out = LinkedHashMap<String, Entry>()
            if (text == null) {
                legacy.orEmpty().split("\n").filter { it.isNotEmpty() }.forEach {
                    out[it] = Entry(it, it.hashCode(), lastSeen = now, shown = true, everywhere = true)
                }
                return DeliveredLog(out)
            }
            runCatching {
                val a = JSONArray(text)
                for (i in 0 until a.length()) {
                    val o = a.getJSONObject(i)
                    val e = Entry(
                        o.getString("id"), o.getInt("slot"), o.optString("event"), o.optString("headline"),
                        o.optInt("tier"), strings(o.optJSONArray("names")), strings(o.optJSONArray("places")).toSet(),
                        o.optDouble("lat"), o.optDouble("lon"), o.optLong("seen"), o.optBoolean("shown"),
                        o.optBoolean("cancelled"), o.optBoolean("everywhere"), o.optBoolean("moved"),
                        o.optBoolean("ended"), o.optInt("misses"),
                        o.optLong("expiresAt").takeIf { it > 0 }, o.optString("track").ifEmpty { null },
                    )
                    out[e.id] = e
                }
            }
            return DeliveredLog(out)
        }

        private fun strings(a: JSONArray?): List<String> = (0 until (a?.length() ?: 0)).map { a!!.getString(it) }
    }
}
