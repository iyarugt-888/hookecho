package io.hookecho.HookEcho.wear

import io.hookecho.HookEcho.*
import java.io.File
import java.time.Instant
import java.time.ZoneId
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

/** The phone's real desk against the watch's real handler, rules and evaluator. */
class RuleSyncTest {
    private val now = testHour + 240

    private class Disk : RuleDisk {
        val values = HashMap<String, String?>()
        var broken = false
        override fun get(key: String) = values[key]
        override fun put(values: Map<String, String?>) = !broken.also { if (!it) this.values.putAll(values) }
    }

    private inner class Watch(val disk: Disk = Disk(), var data: RuleData = RuleData(today = exampleToday()), var pin: String? = null) {
        val redrawn = mutableListOf<Int>()
        var clock = now
        var book = RuleBook(disk) { clock }
        fun host() = RuleHost(book, { pin }, { data }, { clock }, { redrawn += it })
        fun restart() { book = RuleBook(disk) { clock } }
        fun local(i: Int, rule: WeatherRule?) = book.save(i, rule, book.slot(i).rev, "watch")
    }

    private inner class Phone(val watch: Watch, node: String = "node") {
        var desk = RuleDesk(node, "Watch")
        private var seq = 0L
        val c get() = desk.catalog!!
        init { say(RuleAsk(RuleLink.id(), RuleAct.catalog)) }
        fun reply(a: RuleAsk) = RuleReply.read(watch.host().answer(a.bytes()), a.id)!!
        fun say(a: RuleAsk) = reply(a).also { desk.take(a, it, ++seq, now) }
        fun save(i: Int, rule: String?): RuleReply? {
            desk.edit(i, rule)
            desk.queue(i, RuleLink.id(), now)
            return desk.asks(now).singleOrNull { it.slot == i }?.let(::say)
        }
        fun restart() { desk = RuleDesk.of(desk.json())!! }
        fun preview(rule: String, i: Int = 0) = reply(RuleAsk(RuleLink.id(), RuleAct.preview, i, rule))
    }

    private val v1 = rulePresets.getValue("Rain or temp").json()
    private val v2 = rulePresets.getValue("Cold rain").json()

    @Test fun bothVersionsRoundTripInEverySlot() {
        val w = Watch(); val p = Phone(w)
        assertEquals(listOf(1, 2), listOf(v1, v2).map { JSONObject(it).getInt("v") })
        for (i in 0 until RuleLink.SLOTS) for (rule in listOf(v1, v2)) {
            assertEquals("saved", p.save(i, rule)!!.status)
            assertEquals(WeatherRule.parse(rule), WeatherRule.parse(w.book.raw(i)!!))
            assertEquals(RuleDesk.Status.Saved, p.desk.status(i))
            assertEquals("phone", p.desk.slots[i].seen!!.by)
        }
        assertEquals(listOf(0, 0, 1, 1, 2, 2, 3, 3), w.redrawn)
        assertEquals("saved", p.save(1, null)!!.status)
        assertTrue(w.book.slot(1).cleared)
        assertNull(w.book.raw(1))
        assertEquals(listOf(2L, 3L, 2L, 2L), p.desk.slots.map { it.seen!!.rev })
    }

    @Test fun catalogIsTheRegistryAndEveryFormItAllowsIsValid() {
        val w = Watch(data = RuleData(today = exampleToday(), model = PhoneData.parseForecast(
            File("src/test/resources/phone_forecast_bg_okc.json").readText(), Instant.ofEpochSecond(testHour - 7200))), pin = "ACRT2")
        val c = Phone(w).c
        assertEquals(ruleMetrics.keys.toList(), c.metrics.keys.toList())
        assertEquals(ruleMetrics.values.map { it.label to it.source.name }, c.metrics.values.map { it.label to it.source })
        assertEquals(RuleWindow.entries.map { it.label }, c.windows.map { it.label })
        assertEquals("°F", c.metrics.getValue("model/t2m").unit)
        assertEquals(rulePresets.values.toList(), c.presets.map { WeatherRule.parse(RuleForm.of(it.second, c)!!.json(c)) })
        val start = RuleForm.of(c.start, c)!!
        var checked = 0
        fun valid(f: RuleForm) {
            if (f.problems(c).isNotEmpty()) return
            assertNotNull(f.json(c), RuleBook.exact(f.json(c)))
            assertEquals(f, RuleForm.of(f.json(c), c))
            checked++
        }
        for (m in c.metrics.values) for (test in c.tests) for (win in c.windows) {
            var f = start.reading(m, c).compare(test.id, c)
            // What the form offers is exactly what the watch takes.
            val offered = f.windowNote(win, c).isEmpty()
            if (f.problems(c).isEmpty()) assertEquals("${m.id} ${test.id} ${win.id}", offered, RuleBook.exact(f.window(win).json(c)) != null)
            if (!offered) continue
            f = f.window(win)
            valid(f)
            if (m.alternate) for (o in f.alternates(c)) valid(f.copy(no = RuleCatalog.OTHER + o.id))
            if (f.secondNote(c).isEmpty()) for (j in c.joins) {
                val two = f.join(j.id, c)
                valid(two)
                // Backing out of the comparison leaves nothing behind that needs it.
                valid(two.compare(c.always, c))
            }
        }
        assertTrue("$checked", checked > 1500)
    }

    @Test fun whatIsMissingOnTheWatchIsExplained() {
        val c = Phone(Watch()).c
        val river = RuleForm.of(c.start, c)!!.reading(c.metrics.getValue("stage"), c)
        assertTrue(river.problems(c).single().contains("Pin a gauge"))
        val model = RuleForm.of(c.start, c)!!.reading(c.metrics.getValue("model/cape"), c)
        assertTrue(model.problems(c).isEmpty())
        assertTrue(model.compare("Below", c).problems(c).single().contains("Watch tiles"))
        assertEquals("Hourly readings only", river.windowNote(c.windows[1], c))
    }

    @Test fun unitsStayWithTheirThreshold() {
        val c = Phone(Watch()).c
        val f = RuleForm.of(c.start, c)!!.reading(c.metrics.getValue("temp°F"), c).compare("AtMost", c).copy(limit = 32.0)
        assertEquals("If Temperature ≤ 32°F, show value and unit. Otherwise value and unit", f.sentence(c))
        assertEquals(listOf("°F", "°C"), c.units(f.metric(c)).map { it.unit })
        val other = f.reading(c.metrics.getValue("temp°C"), c)
        assertFalse(other.compares(c))
        assertEquals(0.0, other.limit, 0.0)
        val p = Phone(Watch())
        assertEquals("48°F", p.preview(f.compare(c.always, c).json(c)).preview!!.short)
        assertEquals("9°C", p.preview(other.json(c)).preview!!.short)
        assertEquals("kt", c.metrics.getValue("gustkt").unit)
    }

    @Test fun previewIsTheComplicationsOwnReading() {
        val w = Watch(); val p = Phone(w)
        for (rule in rulePresets.values) {
            val want = w.data.evaluate(rule, now).first()
            val got = p.preview(rule.json()).preview!!
            assertEquals(want.reading.short, got.short)
            assertEquals(want.reading.long, got.long)
            assertEquals(want.reading.state.name, got.state)
            assertEquals(want.until?.epochSecond ?: 0, got.until)
        }
        val zone = ZoneId.of("America/Chicago")
        val rain = rulePreview(rulePresets.getValue("Rain or temp"), w.data, now, zone)
        assertTrue(rain.source, rain.source.contains("35.47"))
        assertEquals("12 pm", rain.valid)
        assertTrue(rain.valid, rain.valid.matches(Regex("\\d{1,2}(:\\d\\d)? ?[ap]m")))
        assertTrue(rain.expires, rain.expires.endsWith("1:00 pm"))
        // The hour shown is the hour picked, not this one.
        val first = rulePreview(rulePresets.getValue("Rain ≥50%"), w.data, now)
        assertEquals(first.short, first.valid)
    }

    @Test fun staleAndMissingPreviewsClaimNoTimeOrSource() {
        val w = Watch(); val p = Phone(w)
        w.clock = now + 20 * 3600
        p.preview(v1).preview!!.let { assertEquals("Stale", it.state); assertEquals("", it.valid + it.source) }
        w.data = RuleData()
        p.preview(v1).preview!!.let { assertEquals("Missing", it.state); assertEquals("No data", it.short); assertEquals(0L, it.until) }
    }

    @Test fun badRulesAreRefusedAndChangeNothing() {
        val w = Watch(); val p = Phone(w)
        p.save(0, v1)
        val before = HashMap(w.disk.values)
        val bad = listOf("{", "", v2.replace("\"v\":2", "\"v\":1"), v1.replace("\"v\":1", "\"v\":3"), v1.replace("chance", "nonsense"),
            JSONObject(v1).put("later", 1).toString(), JSONObject(v2).apply { getJSONObject("second").put("later", 1) }.toString(),
            JSONObject(v1).put("title", "eight888").toString(), JSONObject(v1).put("limit", 1e9).toString())
        for (rule in bad) {
            assertEquals(rule, "invalid", p.preview(rule).status)
            assertEquals(rule, "invalid", p.save(0, rule)!!.status)
            assertEquals(RuleDesk.Status.Refused, p.desk.status(0))
            p.desk.discard(0)
        }
        for (b in listOf(ByteArray(9000), "{".toByteArray(), byteArrayOf()))
            assertTrue(RuleReply.read(w.host().answer(b), RuleLink.id())!!.status in setOf("oversized", "malformed"))
        assertEquals(before, w.disk.values)
        assertEquals(listOf(0), w.redrawn)
    }

    @Test fun lostAckAndProcessDeathOnBothSidesApplyOnce() {
        val w = Watch(); val p = Phone(w)
        p.desk.edit(0, v1)
        p.desk.queue(0, RuleLink.id(), now)
        val sent = p.desk.asks(now).single()
        w.host().answer(sent.bytes()) // the answer never arrives
        p.restart(); w.restart()
        assertEquals(RuleDesk.Status.Waiting, p.desk.status(0))
        val r = p.say(p.desk.asks(now).single())
        assertEquals("saved" to 1L, r.status to r.applied)
        assertEquals(1L, w.book.slot(0).rev)
        assertEquals(listOf(0, 0), w.redrawn)
        assertEquals(RuleDesk.Status.Saved, p.desk.status(0))
        // The same save arriving once more, after the watch has moved on, still does nothing.
        w.local(0, WeatherRule())
        val late = p.reply(sent)
        assertEquals("saved" to 1L, late.status to late.applied)
        assertEquals(WeatherRule(), WeatherRule.parse(w.book.raw(0)!!))
    }

    @Test fun offlineDraftMeetsAWatchEditAndAsksFirst() {
        val w = Watch(); val p = Phone(w)
        p.save(0, v1)
        p.desk.edit(0, v2); p.desk.queue(0, RuleLink.id(), now)
        w.local(0, WeatherRule(title = "Mine"))
        val r = p.say(p.desk.asks(now).single())
        assertEquals("conflict", r.status)
        assertEquals(RuleDesk.Status.Conflict, p.desk.status(0))
        assertTrue(w.book.raw(0)!!.contains("Mine"))
        p.desk.replace(0)
        // Changed again while the person was deciding.
        w.local(0, WeatherRule(title = "Again"))
        p.desk.queue(0, RuleLink.id(), now)
        assertEquals("conflict", p.say(p.desk.asks(now).single()).status)
        p.desk.replace(0); p.desk.queue(0, RuleLink.id(), now)
        assertEquals("saved", p.say(p.desk.asks(now).single()).status)
        assertEquals(WeatherRule.parse(v2), WeatherRule.parse(w.book.raw(0)!!))
    }

    @Test fun aLocalClearIsNotUndoneByAnOldDraft() {
        val w = Watch(); val p = Phone(w)
        p.save(2, v1)
        p.desk.edit(2, v2); p.desk.queue(2, RuleLink.id(), now)
        w.local(2, null)
        assertEquals("conflict", p.say(p.desk.asks(now).single()).status)
        assertNull(w.book.raw(2))
        assertTrue(p.desk.slots[2].seen!!.cleared)
    }

    @Test fun localSavesObeyTheSameRule() {
        val w = Watch(); val p = Phone(w)
        val shown = w.book.slot(0).rev
        p.save(0, v1)
        assertEquals(RuleBook.Result.Conflict, w.book.save(0, WeatherRule(), shown, "watch"))
        assertEquals(WeatherRule.parse(v1), WeatherRule.parse(w.book.raw(0)!!))
        assertEquals(RuleBook.Result.Saved(2, false), w.book.save(0, null, w.book.slot(0).rev, "watch"))
    }

    @Test fun simultaneousSavesLetExactlyOneThrough() {
        val w = Watch()
        val pool = Executors.newFixedThreadPool(8)
        repeat(50) {
            val base = w.book.slot(0).rev
            val got = pool.invokeAll(List(8) { n -> Callable { w.book.save(0, WeatherRule(title = "$n"), base, "watch") } }).map { it.get() }
            assertEquals(1, got.count { it is RuleBook.Result.Saved })
            assertEquals(7, got.count { it == RuleBook.Result.Conflict })
        }
        pool.shutdown()
        assertEquals(50L, w.book.slot(0).rev)
    }

    @Test fun aSaveForOneWatchIsRefusedByAnother() {
        val a = Watch(); val b = Watch()
        val pa = Phone(a, "a"); val pb = Phone(b, "b")
        pa.save(0, v1)
        assertNull(b.book.raw(0))
        pa.desk.edit(0, v2); pa.desk.queue(0, RuleLink.id(), now)
        val ask = pa.desk.asks(now).single()
        pb.save(0, v1) // same revision number on both
        assertEquals("conflict", RuleReply.read(b.host().answer(ask.bytes()), ask.id)!!.status)
        assertEquals(WeatherRule.parse(v1), WeatherRule.parse(b.book.raw(0)!!))
        // Its app data was cleared and it counts from nothing again.
        b.disk.values.clear()
        assertEquals("conflict", pb.save(0, null)!!.status)
    }

    @Test fun rulesFromBeforeRevisionsAndFromLaterVersionsAreKept() {
        val later = JSONObject(v1).put("v", 3).put("shape", "new").toString()
        val w = Watch(Disk().apply { values["Custom A"] = v1; values["Custom B"] = later })
        val p = Phone(w)
        assertEquals(listOf(1L, 1L, 0L, 0L), p.desk.slots.map { it.seen!!.rev })
        assertEquals(RuleDesk.Status.Saved, p.desk.status(0))
        assertEquals(RuleDesk.Status.Unreadable, p.desk.status(1))
        assertFalse(p.desk.slots[1].seen!!.known)
        assertEquals(later, p.desk.slots[1].seen!!.rule)
        assertEquals("saved", p.save(0, v2)!!.status)
        assertEquals(later, w.book.raw(1))
    }

    @Test fun aFailedWriteIsNotASave() {
        val w = Watch(); val p = Phone(w)
        p.save(0, v1)
        w.disk.broken = true
        assertEquals("failed", p.save(0, v2)!!.status)
        assertEquals(RuleDesk.Status.Waiting, p.desk.status(0))
        w.disk.broken = false
        assertEquals("saved", p.say(p.desk.asks(now).single()).status)
        assertEquals(2L, w.book.slot(0).rev)
    }

    @Test fun messagesStayWithinTheirBounds() {
        val w = Watch(pin = "ACRT2"); val p = Phone(w)
        for (i in 0..3) p.save(i, v2)
        val ask = RuleAsk(RuleLink.id(), RuleAct.catalog)
        val size = w.host().answer(ask.bytes()).size
        assertTrue("$size", size < RuleLink.MAX_REPLY / 2)
    }

    @Test fun conflictScreenNamesWhatIsThere() {
        assertEquals(4, conflictRows(0, RuleSlot(2, v1, by = "phone", at = now), WeatherRule(), {}, {}).size)
        assertEquals(4, conflictRows(0, RuleSlot(2, null), null, {}, {}).size)
    }

    @Test fun releaseBuildKeepsTheCapability() {
        assertTrue(File("src/main/res/values/watch_capabilities.xml").readText().contains(">${RuleLink.CAPABILITY}<"))
        assertTrue(File("src/main/res/raw/keep.xml").readText().contains("@array/android_wear_capabilities"))
        assertTrue(File("src/main/AndroidManifest.xml").readText().contains("wearable.REQUEST_RECEIVED"))
    }

    @Test fun phoneAndWatchOfferTheSameWindAndDeltaFormats() {
        val p = Phone(Watch())
        val c = p.c
        assertTrue(c.metrics.getValue("windDir").direction)
        assertFalse(c.metrics.getValue("windmph").direction)
        assertEquals(1, c.metrics.getValue("spread°C").digits)
        assertEquals(1, c.metrics.getValue("delta3°F").digits)
        val d = exampleToday()
        p.watch.data = RuleData(today = d.copy(hours = listOf(d.hours.first().copy(dir = 270.0))))
        val form = RuleForm.of(c.start, c)!!.reading(c.metrics.getValue("windDir"), c).copy(yes = "{d}")
        assertEquals("W", p.preview(form.json(c)).preview!!.short)
    }

    @Test fun openingAnotherEditorCannotAdvanceAnOlderDraft() {
        val w = Watch()
        val first = w.book.slot(0)
        assertEquals("saved", Phone(w).save(0, v2)!!.status)
        w.restart()
        val other = w.book.slot(0)
        assertEquals(1L, other.rev)
        assertEquals(RuleBook.Result.Conflict, w.book.save(0, null, first.rev, "watch"))
        assertEquals(other, w.book.slot(0))
        assertEquals(3, conflictRows(0, other.copy(known = false), WeatherRule(), {}, {}).size)
    }
}
