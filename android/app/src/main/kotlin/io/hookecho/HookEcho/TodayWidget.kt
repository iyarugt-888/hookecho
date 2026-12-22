package io.hookecho.HookEcho

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.widget.RemoteViews
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.roundToInt
import org.json.JSONObject

internal data class Brief(
    val title: String, val main: String, val detail: String, val footer: String,
    val hourly: List<Pair<Long, Int?>> = emptyList(), val issued: Long = 0,
)

/** Only a forecast with a current bin can supply the headline. Keep gaps in clock order. */
internal fun dailyBrief(point: DailyPoint, body: JSONObject, now: Long, zone: ZoneId): Brief? = runCatching {
    require(point.matches(body) && body.getInt("v") == 1)
    val fetched = body.getLong("now")
    val fc = body.getJSONObject("forecast")
    val issued = fc.optLong("hourlyIssued", fetched)
    require(fetched in 1..now && issued in 1..fetched + 60 && issued <= now)
    val fmt = DateTimeFormatter.ofPattern("MMM d h:mm a", Locale.US).withZone(zone)
    fun time(t: Long) = fmt.format(Instant.ofEpochSecond(t)).replace(" AM"," am").replace(" PM"," pm")
    val title = "Today · %.3f, %.3f".format(Locale.US,point.lat, point.lon)
    val footer = fc.optString("source", "Forecast").take(24) + " · " +
        (if (fc.isNull("hourlyIssued")) "fetched " else "issued ") + time(issued)
    if (now - issued >= 10800) return Brief(title,"Forecast stale","Waiting for phone refresh",footer)
    val rows = fc.getJSONArray("hourly")
    require(rows.length() <= 168)
    val values = (0 until rows.length()).mapNotNull { rows.optJSONObject(it) }
    val hours = values.associateBy { it.getLong("at") }
    fun chance(row: JSONObject?) = row?.optDouble("pop")?.takeIf { it in 0.0..100.0 }?.roundToInt()
    val hourly = values.map { it.getLong("at") to chance(it) }
    val start = now - now % 3600
    val h = hours[start] ?: return Brief(title,"Hourly gap","No value for this hour",footer,hourly,issued)
    val f = h.optDouble("f")
    val temp = if (f in -150.0..160.0) "${f.roundToInt()}°F / ${((f - 32) / 1.8).roundToInt()}°C" else "—"
    val pops = (0..5).map { i -> chance(hours[start + i * 3600]) }
    val line = pops.joinToString("  ") { it?.let { n -> "$n%" } ?: "—" }
    Brief(title, temp + " · " + h.optString("text").take(24), "Precip · 6 h from " + time(start) + "\n" + line, footer, hourly, issued)
}.getOrNull()

class TodayWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        draw(context, manager, ids)
    }
    companion object {
        private fun store(c: Context) = c.getSharedPreferences("today-widget-v1", 0)
        private fun jobs(c: Context) = c.getSharedPreferences("daily-jobs", 0)

        @Synchronized
        fun configure(c: Context, node: String, cfg: DailyConfig, active: Boolean) {
            val p = store(c)
            val key = "cfg:$node"
            if (active && p.getString(key, null) == cfg.json()) return
            p.edit().putString(key, if (active) cfg.json() else null).remove("data:$node").apply()
            refresh(c)
        }

        @Synchronized
        fun accept(c: Context, node: String, cfg: DailyConfig, body: JSONObject) {
            if (jobs(c).getString(node, null) != cfg.json() || cfg.minutes == 0) return
            val p = store(c)
            val old = runCatching { JSONObject(p.getString("data:$node", null)!!) }.getOrNull()
            fun issued(o: JSONObject) = o.optJSONObject("forecast")?.optLong("hourlyIssued", o.optLong("now")) ?: 0L
            if (old != null && issued(old) > issued(body)) return
            if (dailyBrief(cfg.point, body, Instant.now().epochSecond, ZoneId.systemDefault()) == null) return
            p.edit().putString("cfg:$node", cfg.json()).putString("data:$node", body.toString()).apply()
            refresh(c)
        }

        private fun refresh(c: Context) {
            val manager = AppWidgetManager.getInstance(c)
            val ids = manager.getAppWidgetIds(ComponentName(c, TodayWidget::class.java))
            if (ids.isNotEmpty()) draw(c,manager,ids)
        }

        internal fun brief(c: Context): Brief {
            val p = store(c)
            val active = p.all.keys.filter { it.startsWith("cfg:") }.map { it.removePrefix("cfg:") }
                .filter { p.getString("cfg:$it", null) == jobs(c).getString(it,null) }
            val node = active.singleOrNull()
            val cfg = node?.let { DailyConfig.parse(p.getString("cfg:$it",null)) }
            if (cfg != null) {
                val body = runCatching { JSONObject(p.getString("data:$node",null)!!) }.getOrNull()
                if (body != null) dailyBrief(cfg.point,body,Instant.now().epochSecond,ZoneId.systemDefault())?.let { return it }
            }
            return Brief("HookEcho · Today", if (active.size > 1) "Multiple watch locations" else "Awaiting forecast",
                "Use one watch’s Today → Phone updates", "Tap for Connected watch")
        }

        private fun draw(c: Context, manager: AppWidgetManager, ids: IntArray) {
            val b = brief(c)
            val views = RemoteViews(c.packageName, R.layout.widget_today)
            views.setTextViewText(R.id.today_header,b.title)
            views.setTextViewText(R.id.today_main,b.main)
            views.setTextViewText(R.id.today_detail,b.detail)
            views.setTextViewText(R.id.today_source,b.footer)
            views.setOnClickPendingIntent(R.id.today_root, PendingIntent.getActivity(c, 407,
                Intent(c,FacePicker::class.java), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            manager.updateAppWidget(ids,views)
        }
    }
}
