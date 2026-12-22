package io.hookecho.HookEcho.wear

import android.content.Context
import androidx.wear.tiles.TileService
import androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
import com.google.android.gms.tasks.Tasks
import com.google.android.gms.wearable.*
import io.hookecho.HookEcho.DailyConfig
import io.hookecho.HookEcho.DailyPoint
import io.hookecho.HookEcho.PointLink
import java.io.File
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject

internal object TodayStore {
    val changes = MutableStateFlow(0)

    private fun prefs(c: Context) = c.getSharedPreferences("daily-v1", 0)

    fun config(c: Context) = DailyConfig.parse(prefs(c).getString("config", null))

    fun selected(c: Context) =
        config(c)?.takeIf { it.minutes > 0 }?.point
            ?: DailyConfig.parse(prefs(c).getString("last", null))?.point

    fun select(c: Context, p: DailyPoint) {
        if (selected(c) == p || config(c)?.minutes?.let { it > 0 } == true) return
        prefs(c).edit().putString("last", DailyConfig(p, 0, 1, "local").json()).apply()
        refresh(c)
    }

    fun refresh(c: Context) = runCatching {
        RuleStore.refresh(c, RuleSource.Today, RuleSource.Station)
        TileService.getUpdater(c).requestUpdate(TodayTileService::class.java)
        for (type in
            listOf(
                TodayTemperatureComplication::class.java,
                ChanceComplication::class.java,
                PeakChanceComplication::class.java,
                NextRainComplication::class.java,
                WindComplication::class.java,
                GustComplication::class.java,
                DewComplication::class.java,
                PressureComplication::class.java,
            )) ComplicationDataSourceUpdateRequester.create(
                c,
                android.content.ComponentName(c, type),
            )
            .requestUpdateAll()
    }

    @Synchronized
    fun configure(c: Context, p: DailyPoint, minutes: Int): Boolean =
        runCatching {
                val old = config(c)
                val phone =
                    if (minutes == 0 && old != null) old.phone
                    else
                        Tasks.await(
                                Wearable.getCapabilityClient(c)
                                    .getCapability(
                                        PointLink.DAILY_CAPABILITY,
                                        CapabilityClient.FILTER_ALL,
                                    ),
                                6,
                                TimeUnit.SECONDS,
                            )
                            .nodes
                            .sortedWith(compareBy({ !it.isNearby }, { it.id }))
                            .first()
                            .id
                val cfg =
                    DailyConfig(
                        p,
                        minutes,
                        maxOf(System.currentTimeMillis(), (old?.revision ?: 0) + 1),
                        phone,
                    )
                val item = PutDataMapRequest.create(DailyConfig.CONFIG)
                item.dataMap.putString("config", cfg.json())
                Tasks.await(
                    Wearable.getDataClient(c).putDataItem(item.asPutDataRequest().setUrgent()),
                    15,
                    TimeUnit.SECONDS,
                )
                check(prefs(c).edit().putString("config", cfg.json()).commit())
                changes.value++
                refresh(c)
                true
            }
            .getOrDefault(false)

    fun background(c: Context, item: DataItem) {
        runCatching {
            val cfg = config(c) ?: return
            val map = DataMapItem.fromDataItem(item).dataMap
            if (
                cfg.minutes == 0 ||
                    item.uri.host != cfg.phone ||
                    DailyConfig.parse(map.getString("config")) != cfg
            )
                return
            val local = Tasks.await(Wearable.getNodeClient(c).localNode, 5, TimeUnit.SECONDS).id
            if (item.uri.path != DailyConfig.SNAPSHOT + local) return
            val text = map.getString("json") ?: return
            if (text.toByteArray().size <= PointLink.LIMIT)
                synchronized(this) { if (cfg == config(c)) accept(c, cfg.point, JSONObject(text)) }
        }
    }

    private fun file(c: Context, p: DailyPoint) = File(File(c.filesDir, "daily"), p.key + ".json")

    fun read(c: Context, p: DailyPoint) =
        runCatching {
                TodayData.parse(
                    p,
                    JSONObject(file(c, p).readText()),
                    System.currentTimeMillis() / 1000,
                )
            }
            .getOrNull()

    @Synchronized
    fun accept(c: Context, p: DailyPoint, o: JSONObject): Boolean =
        runCatching {
                val f = file(c, p)
                val dir = requireNotNull(f.parentFile)
                dir.mkdirs()
                val prev = runCatching { JSONObject(f.readText()) }.getOrNull()
                val text = merge(p, o, prev, System.currentTimeMillis() / 1000) ?: return false
                val temp = File(dir, "writing")
                temp.writeText(text)
                check(temp.renameTo(f))
                val pinned = config(c)?.point?.let { file(c, it) }
                dir.listFiles()
                    .orEmpty()
                    .filter { it != pinned && it != f }
                    .sortedByDescending { it.lastModified() }
                    .drop(6)
                    .forEach { it.delete() }
                changes.value++
                if (selected(c) == p) refresh(c)
                true
            }
            .getOrDefault(false)

    // Compare independent source clocks. Preserve both the original issue time and attribution.
    fun merge(p: DailyPoint, o: JSONObject, previous: JSONObject?, now: Long): String? {
        if (o.toString().toByteArray().size > PointLink.LIMIT) return null
        val next = TodayData.parse(p, o, now) ?: return null
        val old = previous?.let { TodayData.parse(p, it, now) }
        if (old != null) {
            if (old.fetched > next.fetched) return null
            val prev = requireNotNull(previous)
            if ((old.obs.lastOrNull()?.at ?: 0) > (next.obs.lastOrNull()?.at ?: 0))
                o.put("station", prev.getJSONObject("station"))
            val fc = prev.optJSONObject("forecast")
            if (fc != null) {
                val dest =
                    o.optJSONObject("forecast") ?: JSONObject().also { o.put("forecast", it) }
                fun keep(key: String, issue: String, time: Long) {
                    dest.put(key, fc.getJSONArray(key)).put(issue, time).put("source", old.source)
                }
                if (next.source.isEmpty() || next.source == old.source) {
                    if (
                        old.hours.isNotEmpty() &&
                            (next.hours.isEmpty() || old.hourlyIssued > next.hourlyIssued)
                    )
                        keep("hourly", "hourlyIssued", old.hourlyIssued)
                    if (
                        old.periods.isNotEmpty() &&
                            (next.periods.isEmpty() || old.issued > next.issued)
                    )
                        keep("daily", "issued", old.issued)
                }
            }
        }
        val text = o.toString()
        if (text.toByteArray().size > PointLink.LIMIT || TodayData.parse(p, o, now) == null)
            return null

        return text
    }
}
