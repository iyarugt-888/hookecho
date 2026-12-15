package io.hookecho.HookEcho.wear

import android.content.Context
import com.google.android.gms.tasks.Tasks
import com.google.android.gms.wearable.CapabilityClient
import com.google.android.gms.wearable.MessageEvent
import com.google.android.gms.wearable.Wearable
import io.hookecho.HookEcho.PointLink
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import org.json.JSONObject
import java.time.Instant
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

/** A reply belongs to one attempt on one peer, even when an older request has the same cache key. */
internal class PointAttempt(val node: String, val token: String, val service: String) {
    private var rank = -1
    fun advance(source: String, reply: JSONObject): Boolean {
        if (source != node || reply.optString("token") != token || reply.optString("service") != service) return false
        val next = when (reply.optString("stage")) {
            "queued" -> 0
            "processing" -> 1
            "done", "partial", "failed", "busy", "metered" -> 2
            else -> return false
        }
        if (next <= rank) return false
        rank = next
        return true
    }
}

internal object PointClient {
    private val pending = ConcurrentHashMap<String, Channel<Pair<String, JSONObject>>>()

    fun asset(context: Context, item: com.google.android.gms.wearable.DataItem) {
        val node = item.uri.host ?: return
        runCatching {
            val map = com.google.android.gms.wearable.DataMapItem.fromDataItem(item).dataMap
            val token = map.getString("token") ?: return
            val channel = pending[token] ?: return
            val task = Wearable.getDataClient(context).getFdForAsset(map.getAsset("frame") ?: return)
            val fd = Tasks.await(task, 12, TimeUnit.SECONDS)
            try {
                val input = fd.inputStream ?: return
                val data = java.io.ByteArrayOutputStream()
                val buf = ByteArray(8192)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    require(data.size() + n <= PointLink.MAX_FRAME)
                    data.write(buf, 0, n)
                }
                val o = PointLink.decode(data.toByteArray(), System.currentTimeMillis(), PointLink.MAX_FRAME) ?: return
                if (o.getString("token") == token) channel.trySend(node to o)
            } finally {
                fd.release()
            }
        }
    }

    fun receive(event: MessageEvent) {
        val o = PointLink.decode(event.data, System.currentTimeMillis()) ?: return
        pending[o.getString("token")]?.trySend(event.sourceNodeId to o)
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
            val node = withContext(Dispatchers.IO) {
                val capability = Wearable.getCapabilityClient(app)
                    .getCapability(if (weather) PointLink.MAPS else if (regional) PointLink.REGIONAL else PointLink.CAPABILITY, CapabilityClient.FILTER_REACHABLE)
                Tasks.await(capability, 8, TimeUnit.SECONDS).nodes
                    .sortedWith(compareBy({ !it.isNearby }, { it.id })).firstOrNull()?.id
            }
            if (node == null && (weather || service == "metar" || regional)) {
                status("Connect an updated phone")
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
            val channel = Channel<Pair<String, JSONObject>>(8)
            val client = Wearable.getMessageClient(app)
            val rpc = PointLink.envelope(token, service, System.currentTimeMillis()).put("body", request)
            pending[token] = channel
            var finished = false
            try {
                withContext(Dispatchers.IO) {
                    Tasks.await(client.sendMessage(node, PointLink.REQUEST, rpc.toString().toByteArray()), 8, TimeUnit.SECONDS)
                }
                status("Sent · waiting for phone")
                withTimeout(if (service == "metar") 60_000L else PointLink.TTL) {
                    for ((source, reply) in channel) {
                        if (!attempt.advance(source, reply)) continue
                        when (reply.getString("stage")) {
                            "queued" -> status("Queued on phone")
                            "processing" -> status("Processing on phone")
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
                }
                finished = true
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
