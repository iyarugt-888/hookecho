package io.hookecho.HookEcho.wear

import android.Manifest
import android.app.Application
import android.app.NotificationManager
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.FeatureInfo
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.Signature
import android.content.pm.SigningInfo
import android.os.Bundle
import androidx.test.core.app.ApplicationProvider
import java.io.ByteArrayInputStream
import java.io.File
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.time.Instant
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The whole update, from fixtures: no network, and nothing is installed anywhere. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class UpdateRunTest {
    private val app get() = ApplicationProvider.getApplicationContext<Application>()
    private val packages get() = shadowOf(app.packageManager)
    private val installer get() = app.packageManager.packageInstaller
    private val sha = "0123456789abcdef0123456789abcdef01234567"
    private val apk = ByteArray(200_000) { (it * 31).toByte() }
    private val ours = Signature("aa11")
    private val asked = ArrayList<String>()
    /** What the release serves, and how it goes wrong. */
    private var served = apk
    private var cut = Int.MAX_VALUE
    private var during: () -> Unit = {}

    private fun hash(b: ByteArray) = MessageDigest.getInstance("SHA-256").digest(b).joinToString("") { "%02x".format(it) }
    private fun target(build: Long = 900) = Announcement(build, sha, "0.9.0", 90000, hash(apk))
    private val state get() = WatchUpdater.load(app)
    private fun run(manual: Boolean = false, attempt: Int = 0) = WatchUpdater.run(app, manual, "phone", attempt)
    private fun status(code: Int, session: Int = state.sessionId) = WatchUpdater.onStatus(app, Intent()
        .putExtra(PackageInstaller.EXTRA_STATUS, code).putExtra(PackageInstaller.EXTRA_SESSION_ID, session).putExtra(WatchUpdater.EXTRA_BUILD, 900L))

    private fun signed(by: Signature) = SigningInfo().also { shadowOf(it).setSignatures(arrayOf(by)) }
    /** What Android reads in the downloaded file. */
    private fun archive(by: Signature = ours, name: String = UpdateProtocol.PACKAGE, code: Long = 130000, build: Long = 900) {
        packages.setPackageArchiveInfo(File(app.filesDir, "updates/build-900.apk").absolutePath, PackageInfo().apply {
            packageName = name
            longVersionCode = code
            signingInfo = signed(by)
            reqFeatures = arrayOf(FeatureInfo().apply { this.name = "android.hardware.type.watch" })
            applicationInfo = ApplicationInfo().apply {
                packageName = name
                metaData = Bundle().apply {
                    putString("io.hookecho.variant", "wear"); putString("io.hookecho.build", "build-$build"); putString("io.hookecho.sha", "sha-$sha")
                }
            }
        })
    }

    @Before fun fixtures() {
        if (!androidx.work.WorkManager.isInitialized()) androidx.work.WorkManager.initialize(app,
            androidx.work.Configuration.Builder().setExecutor {}.build())
        packages.getInternalMutablePackageInfo(app.packageName).signingInfo = signed(ours)
        packages.setCanRequestPackageInstalls(true)
        archive()
        // The test is a local build, which only this lets a CI build replace.
        WatchUpdater.saveConfig(app, UpdateConfig(auto = true, unattended = true, allowOverDev = true))
        WatchUpdater.connect = { url ->
            asked += url.substringAfterLast('/')
            val all = if (url.endsWith("build.json")) JSONObject().put("build", 900).put("sha", sha)
                .put("assets", JSONObject().put(UpdateProtocol.APK, hash(apk))).toString().toByteArray() else served
            object : HttpURLConnection(URL(url)) {
                override fun connect() {}
                override fun disconnect() {}
                override fun usingProxy() = false
                override fun getResponseCode() = 200
                override fun getContentLengthLong() = all.size.toLong()
                override fun getInputStream(): InputStream = ByteArrayInputStream(all.copyOf(minOf(all.size, if (url.endsWith("apk")) cut else all.size)))
                    .also { if (url.endsWith("apk")) during() }
            }
        }
        WatchUpdater.onAnnouncement(app, target().toJson().toString())
    }
    @After fun back() { WatchUpdater.connect = { URL(it).openConnection() as HttpURLConnection } }

    private val pin = WatchSettings(locationMode = LocationMode.Manual, homeLat = 35.0, homeLon = -97.0)
    private val point = NwsAlerts.pointUrl(35.0, -97.0)
    private fun warn(vararg rows: Alert) = WarningComplication.publish(app, point, rows.toList(), Instant.now())
    private val tornado get() = Alert("w1", "Tornado Warning", "Test", "Extreme", "Immediate", "Test area", Instant.now().plusSeconds(1800), "", "")

    @Test fun aVerifiedBuildIsHandedToAndroidOnce() {
        assertEquals(WatchUpdater.Outcome.Done, run())
        assertEquals(Phase.Installing, state.phase)
        assertEquals(1, installer.mySessions.size)
        assertEquals("not again while that goes on", WatchUpdater.Outcome.Done, run())
        assertEquals(1, asked.count { it.endsWith("apk") })
    }

    @Test fun aTransferCutOffIsTriedAgainAndAWrongFileIsNot() {
        cut = 90_000
        assertEquals(WatchUpdater.Outcome.Retry, run())
        assertEquals(Phase.Failed, state.phase)
        assertEquals(0L, state.rejectedBuild)
        assertTrue(state.message, "cut off" in state.message)
        assertTrue("nothing half done is installed", installer.mySessions.isEmpty())
        cut = Int.MAX_VALUE
        run(attempt = 1)
        assertEquals(Phase.Installing, state.phase)
        // The same length, other bytes.
        status(PackageInstaller.STATUS_FAILURE)
        File(app.filesDir, "updates").deleteRecursively()
        served = apk.copyOf().also { it[5] = 0 }
        assertEquals(WatchUpdater.Outcome.Done, run(manual = true))
        assertEquals(Phase.Rejected, state.phase)
        assertEquals(900L, state.rejectedBuild)
    }

    @Test fun aRunThatDiedWithItsProcessIsTakenUpAtOnceButNotForEver() {
        repeat(UpdatePolicy.MAX_ATTEMPTS) {
            // As a killed process leaves it.
            WatchUpdater.update(app) { it.copy(phase = Phase.Downloading, target = target(), sessionId = -1) }
            during = { throw java.net.SocketException("reset") }
            run()
        }
        assertEquals(Phase.Failed, state.phase)
        val before = asked.size
        assertEquals(WatchUpdater.Outcome.Done, run())
        assertEquals("stopped until asked", before, asked.size)
        during = {}
        run(manual = true)
        assertEquals(Phase.Installing, state.phase)
    }

    @Test fun waitingOutAWarningIsNotAFailedAttempt() {
        WatchSettings.save(app, pin)
        warn(tornado)
        for (i in 0..5) assertEquals(WatchUpdater.Outcome.Retry, run(attempt = i))
        assertEquals(Phase.Deferred, state.phase)
        assertTrue("nothing is downloaded meanwhile", asked.isEmpty())
        Thread.sleep(5)
        warn()
        cut = 10
        assertEquals("the first failure, whatever the worker counted", WatchUpdater.Outcome.Retry, run(attempt = 6))
        assertEquals(1, state.attempts)
    }

    @Test fun aWarningThatComesDuringTheDownloadHoldsTheInstallAndIsTold() {
        shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        WatchSettings.save(app, pin)
        during = { warn(tornado) }
        assertEquals(WatchUpdater.Outcome.Retry, run())
        assertEquals(Phase.Deferred, state.phase)
        assertTrue(state.message, "Tornado Warning" in state.message)
        assertTrue("this app is not stopped", installer.mySessions.isEmpty())
        val told = shadowOf(app.getSystemService(NotificationManager::class.java)).allNotifications
        assertTrue(told.any { "Tornado Warning" in it.extras.getCharSequence("android.title").toString() })
        assertEquals("w1", WarningComplication.current(app)?.alertId)
        // Over: it goes on with the file it has.
        during = {}
        Thread.sleep(5)
        warn()
        run(attempt = 1)
        assertEquals(Phase.Installing, state.phase)
        assertEquals(1, asked.count { it.endsWith("apk") })
    }

    @Test fun aDeniedInstallIsNotAskedForAgainByItself() {
        run()
        status(PackageInstaller.STATUS_PENDING_USER_ACTION)
        assertEquals(Phase.WaitingConfirm, state.phase)
        val session = state.sessionId
        // The phone comes back in reach, the app is opened: the prompt that is up stays up.
        WatchUpdater.onAnnouncement(app, target().toJson().toString())
        run()
        assertEquals(session, state.sessionId)
        assertEquals(Phase.WaitingConfirm, state.phase)
        status(PackageInstaller.STATUS_FAILURE_ABORTED)
        assertEquals(Phase.Rejected, state.phase)
        run()
        assertEquals(Phase.Rejected, state.phase)
        run(manual = true)
        assertEquals("by hand it is", Phase.Installing, state.phase)
    }

    @Test fun theAnswerToAnAbandonedSessionIsNotThisOnes() {
        run()
        status(PackageInstaller.STATUS_PENDING_USER_ACTION)
        val old = state.sessionId
        run(manual = true)
        val new = state.sessionId
        assertNotEquals(old, new)
        // Android tells of the first being abandoned only now.
        status(PackageInstaller.STATUS_FAILURE_ABORTED, old)
        assertEquals(Phase.Installing, state.phase)
        assertEquals(0L, state.rejectedBuild)
        status(PackageInstaller.STATUS_SUCCESS)
        assertEquals(Phase.Updated, state.phase)
    }

    @Test fun aPromptLostInARestartIsAskedForAgain() {
        run()
        status(PackageInstaller.STATUS_PENDING_USER_ACTION)
        val lost = state.sessionId
        installer.abandonSession(lost)
        run()
        assertEquals(Phase.Installing, state.phase)
        assertNotEquals(lost, state.sessionId)
    }

    @Test fun packageSignerAndVersionAreStillChecked() {
        for ((what, change) in mapOf<String, () -> Unit>(
            "signed with a different key" to { archive(by = Signature("bb22")) },
            "not io.hookecho.HookEcho" to { archive(name = "io.hookecho.Other") },
            "not build-900" to { archive(build = 899) },
        )) {
            change()
            assertEquals(WatchUpdater.Outcome.Done, run(manual = true))
            assertEquals(what, Phase.Rejected, state.phase)
            assertTrue(state.message, what in state.message)
        }
        packages.getInternalMutablePackageInfo(app.packageName).longVersionCode = 130001
        archive()
        run(manual = true)
        assertTrue(state.message, "lower than the installed" in state.message)
        assertTrue(installer.mySessions.isEmpty())
    }

    @Test fun aRunByHandDuringAnotherIsNotLost() {
        var second: WatchUpdater.Outcome? = null
        during = { second = run(manual = true) }
        run()
        assertEquals(WatchUpdater.Outcome.Retry, second)
        assertEquals(Phase.Installing, state.phase)
    }
}
