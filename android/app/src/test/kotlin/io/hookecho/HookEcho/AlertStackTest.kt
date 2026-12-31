package io.hookecho.HookEcho

import android.app.AlarmManager
import android.app.Application
import android.app.ForegroundServiceStartNotAllowedException
import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Looper
import androidx.work.ListenableWorker
import androidx.work.WorkInfo
import androidx.work.WorkManager
import androidx.work.testing.TestWorkerBuilder
import androidx.work.testing.WorkManagerTestInitHelper
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowAlarmManager
import java.io.File
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/** The real service, receivers and worker, on Android 15's framework code. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = Application::class)
class AlertStackTest {
    private val app: Context get() = RuntimeEnvironment.getApplication()
    private val notes get() = app.getSystemService(NotificationManager::class.java)
    private val requests = AtomicInteger()
    @Volatile private var askedOnMain = false
    @Volatile private var offline = false
    @Volatile private var ids = listOf("a")

    private fun reply(url: String): String {
        requests.incrementAndGet()
        if (Looper.myLooper() == Looper.getMainLooper()) askedOnMain = true
        if (offline) throw IOException("offline")
        if ("/points/" in url) return """{"properties":{"relativeLocation":{"properties":{"state":"OK"}}}}"""
        if ("area=" in url) return """{"features":[]}"""
        return """{"features":[${ids.joinToString(",") {
            """{"geometry":null,"properties":{"id":"$it","event":"Tornado Warning","headline":"h $it","status":"Actual","messageType":"Alert"}}"""
        }}]}"""
    }

    @Before
    fun setUp() {
        WorkManagerTestInitHelper.initializeTestWorkManager(app)
        File(app.filesDir, "config").mkdirs()
        File(app.filesDir, "config/settings.json")
            .writeText("""{"markers":[{"name":"Home","lat":35.2,"lon":-97.4}]}""")
        AlertPoll.http = Nws.Http { url, _ -> reply(url) }
        ShadowAlarmManager.setCanScheduleExactAlarms(true)
        AlertService.createChannels(app)
        enable()
    }

    @After
    fun tearDown() {
        AlertPoll.http = Nws.Http(Nws::get)
    }

    private fun enable() {
        app.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().putBoolean("enabled", true).commit()
    }

    private fun alerts() = shadowOf(notes).allNotifications.filter { it.extras.getString("android.title")!!.contains("Tornado") }
    private fun titles() = shadowOf(notes).allNotifications.map { it.extras.getString("android.title")!! }

    private fun <T> offMain(f: () -> T): T {
        val pool = Executors.newSingleThreadExecutor()
        try { return pool.submit(f).get(20, TimeUnit.SECONDS) } finally { pool.shutdown() }
    }

    private fun until(what: String, f: () -> Boolean) {
        val end = System.nanoTime() + 10_000_000_000
        while (!f()) {
            assertTrue("timed out: $what", System.nanoTime() < end)
            Thread.sleep(20)
        }
    }

    @Test
    fun theAlarmChecksOffTheMainThreadAndReArms() {
        AlertAlarm().onReceive(app, Intent())
        until("the alarm's check") { AlertAlarm.nextAt(app) > 0 }
        assertFalse("Android refuses network I/O on the main thread", askedOnMain)
        assertEquals(1, alerts().size)
        val h = AlertPoll.health(app)
        assertEquals(Scheduler.ALARM, h.lastRunBy)
        assertTrue(h.places.values.single().verifiedAt > 0)
        assertNotNull(shadowOf(app.getSystemService(AlarmManager::class.java)).nextScheduledAlarm)
    }

    @Test
    fun aFailedCheckIsNotReportedAsAPoll() {
        offline = true
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        assertEquals("-1", AlertAlarm.health(app).split("\t")[3])
        assertEquals("the Rust panel's six fields", 6, AlertAlarm.health(app).split("\t").size)
        assertEquals(Failure.NETWORK, AlertPoll.health(app).failure)
        offline = false
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        assertTrue(AlertAlarm.health(app).split("\t")[3].toLong() >= 0)
    }

    @Test
    fun overlappingSchedulesAnnounceOnce() {
        val sounded = AtomicInteger()
        val inFlight = CountDownLatch(1)
        AlertPoll.http = Nws.Http { url, _ ->
            inFlight.countDown()
            Thread.sleep(50)
            reply(url).also { if ("point=" in url) sounded.incrementAndGet() }
        }
        val pool = Executors.newFixedThreadPool(4)
        val service = pool.submit { AlertPoll.run(app, Scheduler.SERVICE) }
        inFlight.await()
        val rest = listOf(Scheduler.ALARM, Scheduler.WORKER).map { pool.submit { AlertPoll.run(app, it) } }
        (rest + service).forEach { it.get(20, TimeUnit.SECONDS) }
        pool.shutdown()
        assertEquals("the backups left it to the service", 1, sounded.get())
        assertEquals(1, alerts().size)
        // What one schedule announced, the next one, reading the record afresh, does not.
        val first = alerts().single()
        for (s in Scheduler.entries) offMain { AlertPoll.run(app, s) }
        assertTrue("not posted again", first === alerts().single())
    }

    @Test
    fun android15sTimeLimitStopsTheServiceAndLeavesTheAlarm() {
        val c = Robolectric.buildService(AlertService::class.java).create()
        c.get().onStartCommand(Intent(), 0, 1)
        assertTrue(AlertService.isAlive())
        until("the service's check") { AlertPoll.health(app).serviceNextAt > 0 }
        assertTrue(titles().any { it == "HookEcho is watching your locations" })

        c.get().onTimeout(1, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        assertTrue(shadowOf(c.get()).isStoppedBySelf)
        assertFalse(AlertService.isAlive())
        assertTrue(AlertService.stoppedByOs(app) > 0)
        assertTrue(AlertPoll.health(app).timedOutAt > 0)
        assertTrue(titles().any { "paused" in it })
        assertTrue(AlertAlarm.nextAt(app) > System.currentTimeMillis())
        val n = AlertPoll.now(app)
        assertEquals("Backup alarm, exact", DeliveryText.scheduler(n))
        assertEquals(AlertAlarm.nextAt(app), DeliveryText.nextAt(AlertPoll.health(app), n))

        // The worker must not fight the limit, but still checks.
        shadowOf(app as Application).clearStartedServices()
        assertEquals(ListenableWorker.Result.success(), offMain { worker().doWork() })
        assertNull(shadowOf(app as Application).nextStartedService)

        // Opening the app brings it back and the notice goes.
        AlertService.resumeIfStoppedByOs(app)
        assertNotNull(shadowOf(app as Application).nextStartedService)
        val again = Robolectric.buildService(AlertService::class.java).create()
        again.get().onStartCommand(Intent(), 0, 1)
        assertEquals(0L, AlertService.stoppedByOs(app))
        assertFalse(titles().any { "paused" in it })
        // The old instance's onDestroy arriving late does not mark the new one dead.
        c.destroy()
        assertTrue(AlertService.isAlive())
        again.destroy()
    }

    private fun worker() = TestWorkerBuilder<AlertWorker>(app, Executors.newSingleThreadExecutor()).build()

    /** A service whose foreground start is refused, as after the six hours are spent. */
    class Refused : AlertService() {
        override fun startForegroundNow(n: Notification) =
            throw ForegroundServiceStartNotAllowedException("Time limit already exhausted")
    }

    @Test
    fun denialBeforeServiceCreationStillArmsBackupDelivery() {
        val denied = object : android.content.ContextWrapper(app) {
            override fun startForegroundService(service: Intent): android.content.ComponentName =
                throw SecurityException("Foreground service permission refused")
        }
        AlertService.setEnabled(denied, true)
        assertTrue(AlertAlarm.nextAt(app) > System.currentTimeMillis())
        assertEquals(Failure.START_REFUSED, AlertPoll.health(app).failure)
        assertEquals(ListenableWorker.Result.success(), offMain { worker().doWork() })
        assertEquals(1, alerts().size)
    }

    @Test
    fun aRefusedStartIsRecordedNotFatal() {
        val c = Robolectric.buildService(Refused::class.java).create()
        c.get().onStartCommand(null, 0, 1)
        assertFalse(AlertService.isAlive())
        assertEquals(Failure.START_REFUSED, AlertPoll.health(app).failure)
        assertEquals("refused is not the same as timed out", 0L, AlertPoll.health(app).timedOutAt)
    }

    @Test
    fun deniedNotificationsHoldTheAlertBack() {
        shadowOf(notes).setNotificationsEnabled(false)
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        assertEquals(0, alerts().size)
        assertTrue(AlertPoll.access(app).missing().first().startsWith("Notifications are off"))
        assertTrue("the place itself was verified", AlertPoll.health(app).places.values.single().verifiedAt > 0)
        shadowOf(notes).setNotificationsEnabled(true)
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        assertEquals(1, alerts().size)
    }

    @Test
    fun deniedExactAlarmsFallBackAndSaySo() {
        ShadowAlarmManager.setCanScheduleExactAlarms(false)
        AlertAlarm.arm(app)
        assertNotNull(shadowOf(app.getSystemService(AlarmManager::class.java)).nextScheduledAlarm)
        assertEquals("Backup alarm, on Android's schedule", DeliveryText.scheduler(AlertPoll.now(app)))
        // The grant arrives.
        ShadowAlarmManager.setCanScheduleExactAlarms(true)
        BootReceiver().onReceive(app, Intent(AlarmManager.ACTION_SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED))
        assertEquals("Backup alarm, exact", DeliveryText.scheduler(AlertPoll.now(app)))
    }

    @Test
    fun aRebootReArmsWithoutRepeatingAnything() {
        offMain { AlertPoll.run(app, Scheduler.SERVICE) }
        assertEquals(1, alerts().size)
        // The reboot: alarms and notifications gone, files kept.
        notes.cancelAll()
        AlertAlarm.cancel(app)
        shadowOf(app as Application).clearStartedServices()

        BootReceiver().onReceive(app, Intent(Intent.ACTION_BOOT_COMPLETED))
        assertNull("Android 15 forbids this service from boot", shadowOf(app as Application).nextStartedService)
        assertTrue(AlertAlarm.nextAt(app) > 0)
        val work = WorkManager.getInstance(app).getWorkInfosForUniqueWork("alert-poll").get()
        assertTrue(work.single().state in setOf(WorkInfo.State.ENQUEUED, WorkInfo.State.RUNNING))

        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        // Still in effect, so it is back, without a second sound.
        assertTrue(silent(alerts().single()))
        notes.cancelAll()
        ids = listOf("a", "b")
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        assertEquals("issued since; the dismissed one stays gone", 1, alerts().size)
        assertFalse(silent(alerts().single()))
    }

    /** FLAG_ONLY_ALERT_ONCE does nothing for a notification that is not on screen. */
    private fun silent(n: Notification) =
        n.group != null && n.groupAlertBehavior == Notification.GROUP_ALERT_SUMMARY && n.flags and Notification.FLAG_GROUP_SUMMARY == 0

    @Test
    fun anAppUpdateRestartsTheWatch() {
        shadowOf(app as Application).clearStartedServices()
        BootReceiver().onReceive(app, Intent(Intent.ACTION_MY_PACKAGE_REPLACED))
        assertNotNull(shadowOf(app as Application).nextStartedService)
        assertTrue(AlertAlarm.nextAt(app) > 0)
        val info = app.packageManager.queryBroadcastReceivers(Intent(Intent.ACTION_MY_PACKAGE_REPLACED).setPackage(app.packageName), 0)
        assertTrue(info.any { it.activityInfo.name.endsWith("BootReceiver") })
    }

    private fun coverage() = titles().filter { "cannot check" in it }

    @Test
    fun aLapseWithNoServiceIsNotifiedOnceAndClears() {
        offline = true
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        assertEquals(0, coverage().size)
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        assertEquals(1, coverage().size)
        notes.cancelAll()
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        assertEquals("dismissed", 0, coverage().size)
        offline = false
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        offline = true
        // Fresh places are not a lapse, however often the next checks fail.
        repeat(3) { offMain { AlertPoll.run(app, Scheduler.ALARM) } }
        assertEquals(0, coverage().size)
    }

    @Test
    fun blockedAlertsAreSaidInTheAppOncePerChange() {
        AlertService.blockedNotice(app)
        assertNull(AlertService.blockedNotice(app))
        shadowOf(notes).setNotificationsEnabled(false)
        assertTrue("Notifications are off" in AlertService.blockedNotice(app)!!)
        assertNull(AlertService.blockedNotice(app))
        shadowOf(notes).setNotificationsEnabled(true)
        assertNull(AlertService.blockedNotice(app))
        notes.createNotificationChannel(android.app.NotificationChannel("warning_v2", "Warnings", NotificationManager.IMPORTANCE_NONE))
        val n = notes.getNotificationChannel("warning_v2").apply { importance = NotificationManager.IMPORTANCE_NONE }
        notes.deleteNotificationChannel("warning_v2"); notes.createNotificationChannel(n)
        assertEquals("Switched off: Warnings.", AlertService.blockedNotice(app))
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        assertEquals(0, alerts().size)
    }

    @Test
    fun switchingOnNeverAsksForTheBatteryExemption() {
        val c = Robolectric.buildActivity(android.app.Activity::class.java).setup()
        AlertService.setEnabled(c.get(), true)
        BootReceiver().onReceive(c.get(), Intent(Intent.ACTION_BOOT_COMPLETED))
        val started = generateSequence { shadowOf(app as Application).nextStartedActivity }.map { it.action }.toList()
        assertFalse(started.toString(), android.provider.Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS in started)
        c.pause().destroy()
    }

    @Test
    fun anEndedWarningIsRelabelledOnlyWhileItIsOnScreen() {
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        ids = emptyList()
        repeat(2) { offMain { AlertPoll.run(app, Scheduler.ALARM) } }
        val n = alerts().single()
        assertTrue(n.extras.getString("android.title")!!.startsWith("Ended: "))
        assertTrue("silently", n.flags and Notification.FLAG_ONLY_ALERT_ONCE != 0)
    }

    @Test
    fun aDismissedWarningIsNotBroughtBack() {
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        notes.cancelAll()
        ids = emptyList()
        repeat(2) { offMain { AlertPoll.run(app, Scheduler.ALARM) } }
        ids = listOf("a")
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        assertEquals(0, alerts().size)
    }

    @Test
    fun theHealthScreenShowsTheRecord() {
        offMain { AlertPoll.run(app, Scheduler.ALARM) }
        val c = Robolectric.buildActivity(AlertHealthActivity::class.java).setup()
        val root = c.get().findViewById<android.view.ViewGroup>(android.R.id.content)
        val text = StringBuilder()
        fun walk(v: android.view.View) {
            if (v is android.widget.TextView) text.append(v.text).append('\n')
            if (v is android.view.ViewGroup) for (i in 0 until v.childCount) walk(v.getChildAt(i))
        }
        walk(root)
        assertTrue(text.toString(), "Home: verified just now" in text)
        assertTrue(text.toString(), "Battery optimisation is on" in text)
        assertTrue(text.toString(), "Check now" in text)
        c.pause().destroy()
    }

    @Test
    fun androidGetsOnlyTheRemainingLifetimeOfAnActiveBulletin() {
        val sink = AlertService.sink(app)
        val now = System.currentTimeMillis()
        val post = AlertPass.Post(905, "Tornado Warning", "Seek shelter", Nws.TIER_WARNING,
            listOf("Home"), 35.2, -97.4, false, now + 90_000)
        assertFalse(sink.show(post.copy(expiresAt = now), sound = true))
        assertTrue(alerts().isEmpty())
        assertTrue(sink.show(post, sound = true))
        assertTrue(alerts().single().timeoutAfter in 1..90_000L)
        sink.revise(post.copy(expiresAt = now + 300_000), ended = false)
        assertTrue(alerts().single().timeoutAfter in 90_001L..300_000L)
        sink.revise(post.copy(cancelled = true, expiresAt = null), ended = false)
        assertEquals(0L, alerts().single().timeoutAfter)
    }
}
