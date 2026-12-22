package io.hookecho.HookEcho.wear

import android.content.Context
import com.google.android.gms.tasks.Tasks
import com.google.android.gms.wearable.CapabilityClient
import com.google.android.gms.wearable.MessageEvent
import com.google.android.gms.wearable.Wearable
import io.hookecho.HookEcho.PointLink
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.selects.onTimeout
import kotlinx.coroutines.selects.select
import org.json.JSONObject
import java.time.Instant
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

/** A reply belongs to one attempt on one peer, even when an older request has the same cache key. */
internal class PointAttempt(val node: String, val token: String, val service: String) {
    private var rank = -1
    private var missed = 0
    private var resent = false
    enum class Check { Wait, Offline, Resume, Resend, Stop }

    // Never redirect a pending request to a second device. Only replay an unacknowledged
    // request or a cacheable analysis job, with its original WorkManager deduplication token.
    fun check(reachable: Boolean): Check {
        if (rank == 3) return Check.Stop
        if (!reachable) {
            missed++
            return if (missed >= 4) Check.Stop else Check.Offline
        }
        val recovered = missed > 0
        missed = 0
        if (!resent && (rank < 0 || (recovered && service in PointLink.weather))) {
            resent = true
            return Check.Resend
        }
        if (rank < 0) return Check.Stop
        return if (recovered) Check.Resume else Check.Wait
    }

    val acknowledged get() = rank >= 0
    fun matches(source: String, reply: JSONObject) = source == node &&
        reply.optString("token") == token && reply.optString("service") == service

    fun advance(source: String, reply: JSONObject): Boolean {
        if (!matches(source,reply)) return false
        if (reply.optString("stage") in listOf("done","partial") && reply.optJSONObject("body") == null) return false
        val next = when (reply.optString("stage")) {
            "queued" -> 0
            "processing" -> 1
            "receiving" -> 2
            "done", "partial", "failed", "busy", "metered", "noCoverage", "transferFailed" -> 3
            else -> return false
        }
        if (next <= rank) return false
        rank = next
        return true
    }
}

internal object PointClient {
    internal class Inbox(val attempt: PointAttempt) {
        // Data and message callbacks can race. Filter before enqueue so repeated progress
        // cannot displace a terminal reply. The consumer advances its retry clock separately.
        private val ingress = PointAttempt(attempt.node, attempt.token, attempt.service)
        val channel = Channel<JSONObject>(4) // queued, processing, receiving, terminal

        @Synchronized
        fun offer(node: String, reply: JSONObject) {
            if (ingress.advance(node, reply)) channel.trySend(reply)
        }
    }
    private val pending = ConcurrentHashMap<String, Inbox>()

    fun asset(context: Context, item: com.google.android.gms.wearable.DataItem) {
        val node = item.uri.host ?: return
        val map = runCatching { com.google.android.gms.wearable.DataMapItem.fromDataItem(item).dataMap }.getOrNull() ?: return
        val token = map.getString("token") ?: return
        val inbox = pending[token] ?: return
        if (node != inbox.attempt.node || inbox.attempt.service !in PointLink.weather) return
        fun stage(name: String) = inbox.offer(node,PointLink.envelope(token,inbox.attempt.service,System.currentTimeMillis()).put("stage",name))
        stage("receiving")
        runCatching {
            val task = Wearable.getDataClient(context).getFdForAsset(requireNotNull(map.getAsset("frame")))
            val fd = Tasks.await(task, 12, TimeUnit.SECONDS)
            try {
                val input = fd.inputStream
                val data = java.io.ByteArrayOutputStream()
                val buf = ByteArray(8192)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    require(data.size() + n <= PointLink.MAX_FRAME)
                    data.write(buf, 0, n)
                }
                val o = requireNotNull(PointLink.decode(data.toByteArray(), System.currentTimeMillis(), PointLink.MAX_FRAME))
                require(inbox.attempt.matches(node,o) && o.optJSONObject("body") != null && o.optString("stage") in listOf("done","partial"))
                inbox.offer(node,o)
            } finally {
                fd.release()
            }
        }.onFailure { stage("transferFailed") }
    }

    fun receive(event: MessageEvent) {
        val o = PointLink.decode(event.data, System.currentTimeMillis()) ?: return
        pending[o.getString("token")]?.offer(event.sourceNodeId,o)
    }

    suspend fun request(context: Context, ask: ForecastAsk, status: (String?) -> Unit) {
        val service = if (ask.group == ForecastGroup.Environment) "environment" else "point"
        exchange(context, JSONObject(ask.request()), service, ask.phoneModels, status) { body ->
            val at = minOf(Instant.now(), Instant.ofEpochSecond(body.getLong("now")))
            withContext(Dispatchers.IO) {
                val json = body.toString()
                val forecast = PhoneData.parseForecast(json, at)
                ensureActive()
                forecast != null && ask.matches(forecast) &&
                    PhoneData.accept(context, PhoneData.PATH_FORECAST, json, at)
            }
        }
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    suspend fun exchange(
        context: Context,
        request: JSONObject,
        service: String,
        foreground: Boolean,
        status: (String?) -> Unit,
        accept: suspend (JSONObject) -> Boolean,
    ) {
        val app = context.applicationContext
        status("Finding phone…")
        try {
            val weather = service in PointLink.weather
            val models = request.optJSONArray("models")
            val regional = models != null && (models.length() > 1 || models.optString(0) in listOf("rap", "nam-nest"))
            val name = when {
                weather && request.optString("source") == "storm" -> PointLink.STORM_CAPABILITY
                weather && request.optString("source") == "goes" -> PointLink.GOES_CAPABILITY
                service == "wpc" || request.optString("field") in PointLink.rain -> PointLink.RAIN_CAPABILITY
                service == PointLink.DAILY -> PointLink.DAILY_CAPABILITY
                weather -> PointLink.MAPS
                regional -> PointLink.REGIONAL
                else -> PointLink.CAPABILITY
            }
            suspend fun peers(filter: Int) = withContext(Dispatchers.IO) {
                val capability = Wearable.getCapabilityClient(app).getCapability(name,filter)
                Tasks.await(capability, 6, TimeUnit.SECONDS).nodes
            }
            val node = peers(CapabilityClient.FILTER_REACHABLE)
                .sortedWith(compareBy({ !it.isNearby }, { it.id })).firstOrNull()?.id
            if (node == null && (weather || service == "metar" || regional)) {
                status(if (peers(CapabilityClient.FILTER_ALL).isNotEmpty()) "Phone offline · retry" else "Pair or update phone")
                return
            }
            if (node == null || foreground) {
                // A legacy phone or a comparison explicitly tied to the foreground workspace.
                val sent = CompletableDeferred<Int>()
                PhoneData.requestForecast(app, request.toString()) { sent.complete(it) }
                status(if (withTimeoutOrNull(9000) { sent.await() } == 1) "Open HookEcho on phone" else "Phone disconnected")
                return
            }
            val token = UUID.randomUUID().toString()
            val attempt = PointAttempt(node, token, service)
            val inbox = Inbox(attempt)
            val client = Wearable.getMessageClient(app)
            val rpc = PointLink.envelope(token, service, System.currentTimeMillis()).put("body", request)
            val bytes = rpc.toString().toByteArray()
            require(bytes.size <= 4096)
            pending[token] = inbox
            var finished = false
            try {
                suspend fun send() = withContext(Dispatchers.IO) {
                    runCatching {
                        Tasks.await(client.sendMessage(node, PointLink.REQUEST, bytes), 8, TimeUnit.SECONDS)
                    }.isSuccess
                }
                status(if (send()) "Sent · waiting for phone" else "Checking phone link…")
                withTimeout(if (service == "metar") 60_000L else PointLink.TTL) {
                    var checking = false
                    while (true) {
                        val wait = if (checking || !attempt.acknowledged) 6000L else 15000L
                        var reply = select<JSONObject?> { inbox.channel.onReceive { it }; onTimeout(wait) { null } }
                        val online = reply == null && peers(CapabilityClient.FILTER_REACHABLE).any { it.id == node }
                        // A terminal reply may have arrived while Play services resolved the peer.
                        if (reply == null) reply = inbox.channel.tryReceive().getOrNull()
                        if (reply == null) {
                            checking = !online
                            when (attempt.check(online)) {
                                PointAttempt.Check.Wait -> Unit
                                PointAttempt.Check.Offline -> status("Phone offline · reconnecting")
                                PointAttempt.Check.Resume -> status("Reconnected · waiting")
                                PointAttempt.Check.Resend -> status(if (send()) "Resent · waiting" else "Checking phone link…")
                                PointAttempt.Check.Stop -> {
                                    status(if (online) "No phone reply · retry" else "Phone offline · retry")
                                    return@withTimeout
                                }
                            }
                            continue
                        }
                        if (!attempt.advance(node, reply)) continue
                        checking = false
                        when (reply.getString("stage")) {
                            "queued" -> status("Queued on phone")
                            "processing" -> status("Processing on phone")
                            "receiving" -> status("Receiving frame…")
                            "transferFailed" -> { status("Transfer failed · retry"); break }
                            "noCoverage" -> { status("Outside map coverage"); break }
                            "metered" -> { status("Loop needs unmetered phone"); break }
                            "busy" -> { status("Phone busy · retry"); break }
                            "failed" -> { status("Phone request failed"); break }
                            else -> {
                                val body = reply.getJSONObject("body")
                                val kept = accept(body)
                                status(when {
                                    !kept -> "Rejected stale or mismatched reply"
                                    !body.optBoolean("done") -> "Partial forecast · retry"
                                    else -> null
                                })
                                break
                            }
                        }
                    }
                    finished = true
                }
            } finally {
                pending.remove(token)
                if (!finished) runCatching {
                    val cancel = PointLink.envelope(token, service, System.currentTimeMillis())
                    client.sendMessage(node, PointLink.CANCEL, cancel.toString().toByteArray())
                }
            }
        } catch (_: TimeoutCancellationException) {
            status("Phone timed out · retry")
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            status("Phone unavailable · retry")
        }
    }
}
