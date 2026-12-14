package io.hookecho.HookEcho.wear

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The watch self-update's rules (UpdatePolicy.kt), without a device. */
class UpdatePolicyTest {
    private val shaA = "0123456789abcdef0123456789abcdef01234567"
    private val shaB = "fedcba9876543210fedcba9876543210fedcba98"
    private val apkSum = "a".repeat(64)
    private val on = UpdateConfig(auto = true)
    private val now = 1_000_000_000L

    private fun ann(build: Long, sha: String = shaA, wear: String = apkSum) =
        Announcement(build, sha, "0.9.0", 90000, wear, at = now)

    private fun decide(installed: Installed, target: Announcement, state: UpdateState = UpdateState(), cfg: UpdateConfig = on, manual: Boolean = false) =
        UpdatePolicy.decide(installed, target, state, cfg, manual, now)

    @Test
    fun theAnnouncementRoundTripsAndRejectsWhatItCannotActOn() {
        val a = ann(812)
        assertEquals(a, Announcement.parse(a.toJson().toString()))
        // The phone's JSON (WatchUpdateSync.announcement) has the same fields.
        val phone = """{"protocol":1,"build":812,"sha":"$shaA","version":"0.9.0","code":90000,"wear_sha256":"","at":5}"""
        assertEquals(812L, Announcement.parse(phone)!!.build)
        assertEquals("", Announcement.parse(phone)!!.wearSha256)
        assertNull(Announcement.parse(phone.replace("\"protocol\":1", "\"protocol\":2")))
        assertNull(Announcement.parse(phone.replace("\"build\":812", "\"build\":0")))
        assertNull(Announcement.parse(phone.replace(shaA, "abc")))
        assertNull(Announcement.parse(phone.replace("\"wear_sha256\":\"\"", "\"wear_sha256\":\"xyz\"")))
        assertNull(Announcement.parse("not json"))
    }

    @Test
    fun onlyANewerBuildIsInstalledAndNeverOverALocalBuildUnlessAllowed() {
        val at800 = Installed(800, shaB, 90000)
        assertTrue(decide(at800, ann(812)) is UpdatePolicy.Decision.Install)
        // Same version code, newer run: still an update (Android allows an equal code).
        assertTrue(decide(Installed(811, shaB, 90000), ann(812)) is UpdatePolicy.Decision.Install)
        // Older: never, not even by hand.
        val older = decide(at800, ann(790), manual = true) as UpdatePolicy.Decision.Skip
        assertEquals(Phase.UpToDate, older.phase)
        // The same build: up to date; the same number from another commit: refused.
        assertEquals(Phase.UpToDate, (decide(Installed(812, shaA, 90000), ann(812)) as UpdatePolicy.Decision.Skip).phase)
        assertEquals(Phase.Rejected, (decide(Installed(812, shaB, 90000), ann(812)) as UpdatePolicy.Decision.Skip).phase)
        // A local build stays unless the setting allows CI over it.
        val dev = Installed(0, "", 90000)
        assertEquals(Phase.DevBuild, (decide(dev, ann(812), manual = true) as UpdatePolicy.Decision.Skip).phase)
        assertTrue(decide(dev, ann(812), cfg = on.copy(allowOverDev = true)) is UpdatePolicy.Decision.Install)
    }

    @Test
    fun repeatsRefusalsAndTheAttemptLimitStopAutomaticButNotManualRuns() {
        val at800 = Installed(800, shaB, 90000)
        val t = ann(812)
        // Automatic sync off: shown as available, installed only by hand.
        assertEquals(Phase.Available, (decide(at800, t, cfg = UpdateConfig()) as UpdatePolicy.Decision.Skip).phase)
        assertTrue(decide(at800, t, cfg = UpdateConfig(), manual = true) is UpdatePolicy.Decision.Install)
        // An install in progress for the same build: a repeated announcement does nothing.
        val busy = UpdateState(phase = Phase.Installing, target = t, updatedAt = now - 60_000)
        assertEquals(Phase.Installing, (decide(at800, t, busy, manual = true) as UpdatePolicy.Decision.Skip).phase)
        // ...unless it went stale (a killed process).
        assertTrue(decide(at800, t, busy.copy(updatedAt = now - UpdatePolicy.STALE_MS - 1)) is UpdatePolicy.Decision.Install)
        val refused = UpdateState(phase = Phase.Rejected, target = t, rejectedBuild = 812)
        assertEquals(Phase.Rejected, (decide(at800, t, refused) as UpdatePolicy.Decision.Skip).phase)
        assertTrue(decide(at800, t, refused, manual = true) is UpdatePolicy.Decision.Install)
        // A newer build is not held back by the old refusal.
        assertTrue(decide(at800, ann(813), refused) is UpdatePolicy.Decision.Install)
        val tired = UpdateState(phase = Phase.Failed, target = t, attempts = UpdatePolicy.MAX_ATTEMPTS)
        assertEquals(Phase.Failed, (decide(at800, t, tired) as UpdatePolicy.Decision.Skip).phase)
        assertTrue(decide(at800, t, tired, manual = true) is UpdatePolicy.Decision.Install)
    }

    private fun manifest(build: Long = 812, sha: String = shaA, apk: String? = apkSum) = JSONObject()
        .put("build", build).put("sha", sha).put("version", "0.9.0")
        .put("assets", JSONObject().put("HookEcho-wsv3-arm64-v8a.apk", "b".repeat(64)).apply { apk?.let { put(UpdateProtocol.APK, it) } })
        .toString()

    @Test
    fun theBuildsReleaseMustNameExactlyThatBuildAndTheWatchApkThePhoneExpects() {
        val t = ann(812)
        assertEquals(null to apkSum, UpdatePolicy.checkManifest(manifest(), t))
        assertNotNull(UpdatePolicy.checkManifest(manifest(build = 813), t).first)
        assertNotNull(UpdatePolicy.checkManifest(manifest(sha = shaB), t).first)
        assertNotNull(UpdatePolicy.checkManifest(manifest(apk = null), t).first)
        // The release's hash disagrees with the one the phone was built with.
        assertNotNull(UpdatePolicy.checkManifest(manifest(apk = "c".repeat(64)), t).first)
        // A phone without the hash (older build) trusts the release's own.
        assertEquals(null to "c".repeat(64), UpdatePolicy.checkManifest(manifest(apk = "c".repeat(64)), ann(812, wear = "")))
        assertNotNull(UpdatePolicy.checkManifest("<html>", t).first)
        // The rolling build.json gives the test action its target.
        val latest = UpdatePolicy.latestFromManifest(manifest(), now)!!
        assertEquals(812L, latest.build)
        assertEquals(apkSum, latest.wearSha256)
    }

    @Test
    fun aDownloadedApkMustBeTheSignedWatchBuildOfThatRun() {
        val t = ann(812)
        val have = Installed(800, shaB, 90000)
        val ours = setOf("key1", "oldkey")
        val good = ArchiveFacts("io.hookecho.HookEcho", 90000, "wear", "build-812", "sha-$shaA", true, setOf("key1"))
        assertNull(UpdatePolicy.checkArchive(good, t, have, ours))
        assertNotNull(UpdatePolicy.checkArchive(null, t, have, ours))
        assertNotNull(UpdatePolicy.checkArchive(good.copy(packageName = "com.evil"), t, have, ours))
        // The phone APK: same package, no watch variant or feature.
        assertNotNull(UpdatePolicy.checkArchive(good.copy(variant = null, watchFeature = false), t, have, ours))
        assertNotNull(UpdatePolicy.checkArchive(good.copy(build = "build-811"), t, have, ours))
        assertNotNull(UpdatePolicy.checkArchive(good.copy(sha = "sha-$shaB"), t, have, ours))
        assertNotNull(UpdatePolicy.checkArchive(good.copy(versionCode = 89999), t, have, ours))
        assertNotNull(UpdatePolicy.checkArchive(good.copy(signers = setOf("otherkey")), t, have, ours))
        assertNotNull(UpdatePolicy.checkArchive(good.copy(signers = null), t, have, ours))
        assertNotNull(UpdatePolicy.checkArchive(good, t, have, null))
    }

    @Test
    fun downloadsComeOnlyFromTheReleaseHostsOverHttps() {
        assertTrue(UpdatePolicy.allowedUrl(UpdateProtocol.apkUrl(812)))
        assertEquals(
            "https://github.com/iyarugt-888/hookecho/releases/download/wsv3-build-812/HookEcho-wsv3-wearos.apk",
            UpdateProtocol.apkUrl(812),
        )
        assertTrue(UpdatePolicy.allowedUrl("https://objects.githubusercontent.com/github-production-release-asset/x"))
        assertTrue(!UpdatePolicy.allowedUrl("http://github.com/x"))
        assertTrue(!UpdatePolicy.allowedUrl("https://evil.example/x"))
        assertTrue(!UpdatePolicy.allowedUrl("https://github.com.evil.example/x"))
        assertTrue(!UpdatePolicy.allowedUrl("https://user@github.com/x"))
        assertTrue(!UpdatePolicy.allowedUrl("https://github.com:8443/x"))
    }

    @Test
    fun installerStatusesMapToPhasesAndRetries() {
        assertEquals(Phase.Updated, UpdatePolicy.phaseFor(0))
        assertEquals(Phase.WaitingConfirm, UpdatePolicy.phaseFor(-1))
        assertEquals(Phase.Rejected, UpdatePolicy.phaseFor(7))
        assertEquals(Phase.Rejected, UpdatePolicy.phaseFor(3))
        assertEquals(Phase.Failed, UpdatePolicy.phaseFor(6))
        assertTrue(UpdatePolicy.retryable(6) && !UpdatePolicy.retryable(5) && !UpdatePolicy.retryable(3))
        assertEquals("FAILURE_INCOMPATIBLE", UpdatePolicy.statusName(7))
        assertEquals("PENDING_USER_ACTION", UpdatePolicy.statusName(-1))
        assertEquals("4.0 of 5.0 MB", UpdatePolicy.progress(4L * 1_048_576, 5L * 1_048_576))
    }

    @Test
    fun theStateSurvivesAWriteAndReadBack() {
        val s = UpdateState(
            Phase.WaitingConfirm, "Confirm", ann(812), "test", 42, 2, 5, -1, "PENDING_USER_ACTION", "x", 811, 800, true, 9,
        )
        assertEquals(s, UpdateState.parse(s.toJson().toString()))
        assertEquals(UpdateState(), UpdateState.parse(null))
        assertEquals(UpdateState(), UpdateState.parse("{broken"))
    }

    @Test
    fun theSettingsStatusLineNamesADisconnectedPhone() {
        val u = UpdateUi(state = UpdateState(Phase.Downloading, "1.0 of 5.0 MB"), phoneConnected = false)
        assertEquals("Phone disconnected · Downloading · 1.0 of 5.0 MB", updateStatusText(u))
        assertEquals("Up to date", updateStatusText(UpdateUi(state = UpdateState(Phase.UpToDate))))
        assertEquals("never", agoText(0, 5))
        assertEquals("2 h ago", agoText(1, 1 + 2 * 3_600_000L))
    }
}
