package io.hookecho.HookEcho.wear

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.provider.Settings
import android.util.Log
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import com.google.android.gms.wearable.DataMapItem
import com.google.android.gms.wearable.PutDataMapRequest
import com.google.android.gms.wearable.Wearable
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

/**
 * Experimental: the watch updates itself to the CI build that matches the phone's.
 *
 * 1. The phone announces its installed build after it was updated (`/hookecho/update`, a
 *    persistent DataItem, so a watch out of reach gets it on reconnecting).
 * 2. [UpdateWorker] decides ([UpdatePolicy.decide]), downloads that build's build.json and watch
 *    APK from its own immutable release (`wsv3-build-N`), and checks the file: SHA-256, package,
 *    the Wear OS variant, run number and commit, version code and signing key.
 * 3. It streams the APK into a PackageInstaller session and commits it, asking on API 31+ for no
 *    user action when the user turned unattended installation on. Android decides: when it wants
 *    confirmation, [InstallStatusReceiver] posts a notification that opens the system's prompt.
 * 4. [PackageReplacedReceiver] records the new build, restores the refresh, tiles and complication,
 *    and the watch tells the phone (`/hookecho/update-status`, `/hookecho/build-info`).
 *
 * Every step logs under [TAG]. State lives in files, so it survives the process being killed and
 * the package being replaced.
 */
object WatchUpdater {
    const val TAG = "HookEchoUpdater"
    private const val PREFS = "watch_updater"
    private const val STATE = "watch_update_state.json"
    private const val ANNOUNCED = "watch_update_announced.json"
    private const val PHONE_BUILD = "watch_update_phone_build.json"
    private const val CHANNEL = "updates"
    private const val NOTIFY_ID = 0x0D7A

    private val lock = Any()
    private val _state = MutableStateFlow(UpdateState())
    val state: StateFlow<UpdateState> = _state
    private val _config = MutableStateFlow(UpdateConfig())
    val config: StateFlow<UpdateConfig> = _config

    /** The system's confirmation intent from the last STATUS_PENDING_USER_ACTION (this process only). */
    @Volatile
    var confirmIntent: Intent? = null

    // ---- what is installed, configured and stored ----

    fun installed(context: Context): Installed {
        val info = runCatching { context.packageManager.getPackageInfo(context.packageName, 0) }.getOrNull()
        return Installed(
            BuildConfig.HOOKECHO_BUILD.toLong(),
            BuildConfig.HOOKECHO_SHA,
            info?.longVersionCode ?: 0,
            info?.versionName.orEmpty(),
        )
    }

    fun loadConfig(context: Context): UpdateConfig {
        val p = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        return UpdateConfig(
            auto = p.getBoolean("auto", false),
            unattended = p.getBoolean("unattended", false),
            chargingOnly = p.getBoolean("chargingOnly", false),
            allowOverDev = p.getBoolean("allowOverDev", false),
        ).also { _config.value = it }
    }

    fun saveConfig(context: Context, c: UpdateConfig) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putBoolean("auto", c.auto).putBoolean("unattended", c.unattended)
            .putBoolean("chargingOnly", c.chargingOnly).putBoolean("allowOverDev", c.allowOverDev)
            .apply()
        _config.value = c
        Log.i(TAG, "config: $c")
        publish(context)
        if (c.auto) UpdateWorker.enqueue(context, manual = false)
    }

    fun load(context: Context): UpdateState =
        synchronized(lock) {
            UpdateState.parse(runCatching { File(context.filesDir, STATE).readText() }.getOrNull()).also { _state.value = it }
        }

    /** Change the stored state with [f] and write it whole (temp file, then rename). */
    fun update(context: Context, f: (UpdateState) -> UpdateState): UpdateState = synchronized(lock) {
        val before = UpdateState.parse(runCatching { File(context.filesDir, STATE).readText() }.getOrNull())
        val after = f(before).copy(updatedAt = System.currentTimeMillis())
        writeAtomic(File(context.filesDir, STATE), after.toJson().toString())
        _state.value = after
        if (after.phase != before.phase || after.message != before.message) {
            Log.i(TAG, "state ${before.phase} -> ${after.phase}: ${after.message}")
        }
        after
    }

    private fun set(context: Context, phase: Phase, message: String, f: (UpdateState) -> UpdateState = { it }) =
        update(context) { f(it).copy(phase = phase, message = message) }.also { publish(context) }

    fun announced(context: Context): Announcement? =
        runCatching { Announcement.parse(File(context.filesDir, ANNOUNCED).readText()) }.getOrNull()

    /** The phone's installed build as it last told us: ("#812 · abc1234 · 0.9.0", when epoch ms). */
    fun phoneBuild(context: Context): String? = runCatching {
        val o = JSONObject(File(context.filesDir, PHONE_BUILD).readText())
        val b = o.optLong("build")
        if (b <= 0) "local build ${o.optString("version")}" else "#$b · ${o.optString("sha").take(7)} · ${o.optString("version")}"
    }.getOrNull()

    // ---- from the phone ----

    /** The phone's announcement arrived (listener or catch-up). */
    fun onAnnouncement(context: Context, json: String) {
        val a = Announcement.parse(json)
        if (a == null) {
            Log.w(TAG, "ignored announcement (protocol or fields): ${json.take(200)}")
            return
        }
        val old = announced(context)
        writeAtomic(File(context.filesDir, ANNOUNCED), a.toJson().toString())
        if (old?.build == a.build && old.sha == a.sha) {
            Log.i(TAG, "announcement #${a.build} repeated; nothing new")
        } else {
            Log.i(TAG, "phone announced #${a.build} ${a.shortSha} v${a.version} code ${a.code} wear ${a.wearSha256.take(12)}")
        }
        val cfg = loadConfig(context)
        val st = settled(context, alone = false)
        // Shown as "available" even with automatic sync off.
        val d = UpdatePolicy.decide(installed(context), a, st, cfg, manual = false, now = System.currentTimeMillis())
        if (d is UpdatePolicy.Decision.Skip && !st.phase.active && st.phase != Phase.WaitingConfirm) {
            set(context, d.phase, d.why) { it.copy(target = a, source = "phone") }
        }
        if (d is UpdatePolicy.Decision.Install) UpdateWorker.enqueue(context, manual = false)
    }

    fun onPhoneBuild(context: Context, json: String) {
        runCatching { JSONObject(json) }.getOrNull() ?: return
        writeAtomic(File(context.filesDir, PHONE_BUILD), json)
    }

    fun onCommand(context: Context, command: String) {
        Log.i(TAG, "phone asks: $command")
        when (command) {
            "check" -> pull(context) { UpdateWorker.enqueue(context, manual = false) }
            "retry" -> retry(context)
        }
    }

    /** Read the phone's latest announcement from the Data Layer (it may have come while we were dead). */
    fun pull(context: Context, done: () -> Unit = {}) {
        runCatching {
            Wearable.getDataClient(context.applicationContext).dataItems
                .addOnSuccessListener { items ->
                    var best: Pair<Long, String>? = null
                    for (item in items) {
                        val path = item.uri.path ?: continue
                        val map = DataMapItem.fromDataItem(item).dataMap
                        val json = map.getString("json") ?: continue
                        // Our own build-info is in the list too; the phone's says so.
                        if (path == UpdateProtocol.PATH_BUILD_INFO && map.getString("side") == "phone") onPhoneBuild(context, json)
                        if (path != UpdateProtocol.PATH_UPDATE) continue
                        val sent = map.getLong("sent")
                        if (best == null || sent > best!!.first) best = sent to json
                    }
                    items.release()
                    best?.let { onAnnouncement(context, it.second) }
                    done()
                }
                .addOnFailureListener { Log.w(TAG, "pull failed: ${it.message}"); done() }
        }.onFailure { Log.w(TAG, "pull unavailable: ${it.message}"); done() }
    }

    // ---- user actions ----

    fun checkNow(context: Context) = pull(context) { UpdateWorker.enqueue(context, manual = true) }

    fun retry(context: Context) {
        update(context) { it.copy(attempts = 0, rejectedBuild = 0) }
        UpdateWorker.enqueue(context, manual = true, source = load(context).source.takeIf { it == "test" } ?: "phone")
    }

    /** Test the same pipeline against the newest published CI build, whatever the phone runs. */
    fun testLatest(context: Context) = UpdateWorker.enqueue(context, manual = true, source = "test")

    /** The system's page for "install unknown apps" for HookEcho, or the app's details page. */
    fun authorizationIntent(context: Context): Intent {
        val pkg = Uri.parse("package:${context.packageName}")
        val unknown = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, pkg).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (unknown.resolveActivity(context.packageManager) != null) return unknown
        Log.w(TAG, "no activity for ACTION_MANAGE_UNKNOWN_APP_SOURCES on this watch; opening app details")
        return Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, pkg).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }

    fun authorized(context: Context): Boolean = context.packageManager.canRequestPackageInstalls()

    /** Open the system's confirmation for a pending install; false when there is none in this process. */
    fun confirm(context: Context): Boolean {
        val i = confirmIntent ?: return false
        return runCatching {
            context.startActivity(Intent(i).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            true
        }.getOrElse { Log.w(TAG, "confirm intent failed: ${it.message}"); false }
    }

    // ---- the pipeline (in UpdateWorker) ----

    /** What the worker should do next. */
    enum class Outcome { Done, Retry }

    private val running = java.util.concurrent.atomic.AtomicBoolean(false)

    /** One pipeline at a time in this process, whatever WorkManager does with replaced work. */
    fun run(context: Context, manual: Boolean, source: String, runAttempt: Int): Outcome {
        if (!running.compareAndSet(false, true)) {
            Log.i(TAG, "run skipped: another update run is in progress")
            // One by hand took the place of the work now running, which can no longer retry.
            return if (manual) Outcome.Retry else Outcome.Done
        }
        return try {
            runLocked(context, manual, source, runAttempt)
        } finally {
            running.set(false)
        }
    }

    private fun runLocked(context: Context, manual: Boolean, source: String, runAttempt: Int): Outcome {
        val cfg = loadConfig(context)
        val have = installed(context)
        Log.i(TAG, "run manual=$manual source=$source attempt=$runAttempt installed=${have.label} code=${have.code} sdk=${Build.VERSION.SDK_INT} ${Build.MANUFACTURER} ${Build.MODEL} cfg=$cfg")
        val target = when (source) {
            "test" -> try {
                val json = fetchText(UpdateProtocol.LATEST_MANIFEST)
                UpdatePolicy.latestFromManifest(json, System.currentTimeMillis())
                    ?: return fail(context, Phase.Failed, "The rolling build.json names no build", retry = false)
            } catch (e: CheckFailed) {
                return fail(context, Phase.Failed, e.message ?: "Reading the newest build failed", retry = false)
            } catch (e: IOException) {
                return failTransient(context, null, "Reading the newest build: ${e.message}")
            }
            else -> announced(context) ?: run {
                set(context, Phase.Idle, "No build announced by the phone yet")
                return Outcome.Done
            }
        }
        val now = System.currentTimeMillis()
        val st0 = settled(context, alone = true)
        // A new target starts its attempts afresh.
        if (st0.target?.build != target.build) update(context) { it.copy(attempts = 0) }
        val d = UpdatePolicy.decide(have, target, load(context), cfg, manual, now)
        if (d is UpdatePolicy.Decision.Skip) {
            Log.i(TAG, "skip: ${d.why}")
            val cur = load(context)
            // After a self-update the interrupted run comes back: keep "Successfully updated".
            val keepUpdated = cur.phase == Phase.Updated && d.phase == Phase.UpToDate && cur.target?.build == target.build
            if (!(cur.phase.active && d.phase.active) && !keepUpdated) {
                set(context, d.phase, d.why) { it.copy(target = target, source = source) }
            }
            return Outcome.Done
        }
        if (!manual) {
            if (deferred(context, target, source)) return Outcome.Retry
            if (cfg.chargingOnly && !charging(context)) {
                set(context, Phase.Deferred, "Waiting for the charger") { it.copy(target = target, source = source) }
                return Outcome.Retry
            }
        }
        if (!authorized(context)) {
            if (!manual) {
                set(context, Phase.WaitingAuth, "Allow HookEcho to install apps: Settings › Software updates › Grant") {
                    it.copy(target = target, source = source)
                }
                notifyAuthorization(context)
                return Outcome.Done
            }
            Log.w(TAG, "not authorized (canRequestPackageInstalls false); continuing because asked by hand, so Android can ask")
        }
        update(context) {
            it.copy(
                target = target, source = source, lastAttempt = now, fromBuild = have.build, lastError = "",
                unattended = cfg.unattended && Build.VERSION.SDK_INT >= 31,
            )
        }
        val apk = try {
            download(context, target)
        } catch (e: IOException) {
            return failTransient(context, target, "Download: ${e.message}")
        } catch (e: CheckFailed) {
            return fail(context, Phase.Rejected, e.message ?: "Verification failed", retry = false, reject = target.build)
        }
        set(context, Phase.Verifying, "Checking the APK")
        val problem = UpdatePolicy.checkArchive(archiveFacts(context, apk), target, have, ownSigners(context))
        if (problem != null) {
            apk.delete()
            return fail(context, Phase.Rejected, problem, retry = false, reject = target.build)
        }
        Log.i(TAG, "verified ${apk.name} (${apk.length()} bytes) for #${target.build}")
        // A download takes minutes on a watch. The file is kept, so waiting costs no second one.
        if (!manual && deferred(context, target, source)) return Outcome.Retry
        return try {
            install(context, apk, target, cfg)
            Outcome.Done
        } catch (e: IOException) {
            failTransient(context, target, "Install session: ${e.message}")
        } catch (e: SecurityException) {
            fail(context, Phase.Rejected, "Android refused the install session: ${e.message}", retry = false, reject = target.build)
        }
    }

    /** A check failed: the same file would fail again, so no retry. */
    private class CheckFailed(message: String) : Exception(message)

    private fun fail(context: Context, phase: Phase, why: String, retry: Boolean, reject: Long = 0): Outcome {
        Log.w(TAG, "failed ($phase): $why")
        set(context, phase, why) { it.copy(lastError = why, rejectedBuild = if (reject > 0) reject else it.rejectedBuild) }
        return if (retry) Outcome.Retry else Outcome.Done
    }

    private fun failTransient(context: Context, target: Announcement?, why: String): Outcome {
        val st = update(context) { it.copy(attempts = it.attempts + 1, lastError = why) }
        // Not the worker's own count: that includes the runs that only waited for a warning to end.
        val more = st.attempts < UpdatePolicy.MAX_ATTEMPTS
        Log.w(TAG, "transient failure ${st.attempts}/${UpdatePolicy.MAX_ATTEMPTS} at #${target?.build}: $why")
        set(context, Phase.Failed, if (more) "$why · retrying" else "$why · stopped; retry from settings")
        return if (more) Outcome.Retry else Outcome.Done
    }

    /**
     * The state, without what a killed process left in it: a prompt whose session is gone, and, for
     * the only run there is ([alone]), work nobody is doing. The session stays named, because its
     * answer may still be on the way.
     */
    private fun settled(context: Context, alone: Boolean): UpdateState {
        val st = load(context)
        if (st.phase != Phase.WaitingConfirm && !(alone && st.phase.active)) return st
        val prompt = st.phase == Phase.WaitingConfirm || st.phase == Phase.Installing
        if (prompt && sessionAlive(context, st)) return st
        Log.i(TAG, "${st.phase} was interrupted")
        return set(context, Phase.Failed, "Interrupted (${st.phase.label}); will try again") {
            it.copy(attempts = it.attempts + if (it.phase.active) 1 else 0)
        }
    }

    private fun sessionAlive(context: Context, st: UpdateState) =
        st.sessionId >= 0 && context.packageManager.packageInstaller.getSessionInfo(st.sessionId) != null

    /** Installing stops this app, so not while a warning is in force here. True when it was put off. */
    private fun deferred(context: Context, target: Announcement, source: String): Boolean {
        val warning = severeWarning(context) ?: return false
        set(context, Phase.Deferred, "Waiting: $warning in force here") { it.copy(target = target, source = source) }
        return true
    }

    /** "Tornado Warning" when a warning is in force at "me" per the last refresh, else null. */
    private fun severeWarning(context: Context): String? {
        return WarningComplication.current(context)?.event
    }

    private fun charging(context: Context): Boolean =
        context.getSystemService(BatteryManager::class.java)?.isCharging == true

    // ---- download ----

    private fun updatesDir(context: Context) = File(context.filesDir, "updates").apply { mkdirs() }

    /** The verified APK for [target] in the updates folder: downloaded, or the one already there. */
    private fun download(context: Context, target: Announcement): File {
        set(context, Phase.Downloading, "build.json for #${target.build}")
        val (problem, sha256) = UpdatePolicy.checkManifest(fetchText(UpdateProtocol.manifestUrl(target.build)), target)
        if (problem != null) throw CheckFailed(problem)
        val dir = updatesDir(context)
        // Only one APK is ever kept: the one being installed.
        dir.listFiles()?.filter { it.name != "build-${target.build}.apk" }?.forEach { it.delete() }
        val apk = File(dir, "build-${target.build}.apk")
        if (apk.exists() && sha256(apk) == sha256) {
            Log.i(TAG, "reusing downloaded ${apk.name}")
            return apk
        }
        val part = File(dir, "build-${target.build}.apk.part")
        val digest = MessageDigest.getInstance("SHA-256")
        var last = 0L
        open(UpdateProtocol.apkUrl(target.build)).use { (conn, input) ->
            val total = conn.contentLengthLong
            if (total > UpdatePolicy.MAX_APK) throw CheckFailed("The APK is $total bytes, over the limit")
            part.outputStream().use { out ->
                val buf = ByteArray(64 * 1024)
                var done = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    done += n
                    if (done > UpdatePolicy.MAX_APK) throw CheckFailed("The APK is over ${UpdatePolicy.MAX_APK} bytes")
                    digest.update(buf, 0, n)
                    out.write(buf, 0, n)
                    if (System.currentTimeMillis() - last > 2000) {
                        last = System.currentTimeMillis()
                        // Progress stays on the watch: not a Data Layer write every two seconds.
                        update(context) { it.copy(phase = Phase.Downloading, message = UpdatePolicy.progress(done, total)) }
                    }
                }
                out.flush()
                out.fd.sync()
                // Cut off on the way is not a wrong file: it may be asked for again.
                if (total > 0 && done < total) throw IOException("cut off at ${UpdatePolicy.progress(done, total)}")
            }
        }
        val got = digest.digest().joinToString("") { "%02x".format(it) }
        if (got != sha256) {
            part.delete()
            throw CheckFailed("SHA-256 mismatch: got ${got.take(12)}…, build.json says ${sha256.take(12)}…")
        }
        if (!part.renameTo(apk)) throw IOException("could not move the download into place")
        Log.i(TAG, "downloaded ${apk.name} ${apk.length()} bytes sha256 $got")
        return apk
    }

    private fun sha256(f: File): String {
        val d = MessageDigest.getInstance("SHA-256")
        f.inputStream().use { i ->
            val buf = ByteArray(64 * 1024)
            while (true) {
                val n = i.read(buf)
                if (n < 0) break
                d.update(buf, 0, n)
            }
        }
        return d.digest().joinToString("") { "%02x".format(it) }
    }

    private fun fetchText(url: String): String = open(url).use { (conn, input) ->
        val out = java.io.ByteArrayOutputStream()
        val buf = ByteArray(8192)
        while (true) {
            val n = input.read(buf)
            if (n < 0) break
            out.write(buf, 0, n)
            if (out.size() > UpdatePolicy.MAX_MANIFEST) throw IOException("build.json is too large")
        }
        if (out.size() < conn.contentLengthLong) throw IOException("build.json was cut off")
        String(out.toByteArray(), Charsets.UTF_8)
    }

    private class Opened(val conn: HttpURLConnection, val input: java.io.InputStream) : AutoCloseable {
        operator fun component1() = conn
        operator fun component2() = input
        override fun close() {
            runCatching { input.close() }
            conn.disconnect()
        }
    }

    /** Tests answer from fixtures here. Which hosts and files are taken is decided by the callers. */
    internal var connect: (String) -> HttpURLConnection = { URL(it).openConnection() as HttpURLConnection }

    /** GET [url], following up to 5 redirects, each to an allowed GitHub host only. */
    private fun open(url: String): Opened {
        var at = url
        repeat(6) {
            if (!UpdatePolicy.allowedUrl(at)) throw CheckFailed("Refusing to download from ${URL(at).host}")
            val conn = connect(at)
            conn.instanceFollowRedirects = false
            conn.connectTimeout = 20_000
            conn.readTimeout = 60_000
            conn.setRequestProperty("User-Agent", "HookEcho-Wear-Updater")
            val code = conn.responseCode
            if (code in 300..399) {
                val next = conn.getHeaderField("Location") ?: throw IOException("redirect without a location")
                conn.disconnect()
                at = URL(URL(at), next).toString()
                return@repeat
            }
            if (code == 404) {
                conn.disconnect()
                throw CheckFailed("Not published: ${URL(url).path.substringAfter("/download/")} (the build's release may have been pruned)")
            }
            if (code != 200) {
                conn.disconnect()
                throw IOException("HTTP $code for ${URL(at).host}")
            }
            return Opened(conn, conn.inputStream)
        }
        throw IOException("too many redirects")
    }

    // ---- verification ----

    private fun archiveFacts(context: Context, apk: File): ArchiveFacts? {
        val flags = PackageManager.GET_META_DATA or PackageManager.GET_SIGNING_CERTIFICATES or PackageManager.GET_CONFIGURATIONS
        val info = context.packageManager.getPackageArchiveInfo(apk.absolutePath, flags) ?: return null
        val meta = info.applicationInfo?.metaData
        val facts = ArchiveFacts(
            packageName = info.packageName,
            versionCode = info.longVersionCode,
            variant = meta?.get("io.hookecho.variant")?.toString(),
            build = meta?.get("io.hookecho.build")?.toString(),
            sha = meta?.get("io.hookecho.sha")?.toString(),
            watchFeature = info.reqFeatures?.any { it.name == "android.hardware.type.watch" } == true,
            signers = signers(info),
        )
        Log.i(TAG, "archive: ${facts.copy(signers = facts.signers?.map { it.take(16) }?.toSet())}")
        return facts
    }

    private fun ownSigners(context: Context): Set<String>? = runCatching {
        signers(context.packageManager.getPackageInfo(context.packageName, PackageManager.GET_SIGNING_CERTIFICATES))
    }.getOrNull()

    /** SHA-256 of each signing certificate, rotation history included; null if unknown. */
    private fun signers(info: PackageInfo?): Set<String>? {
        val s = info?.signingInfo ?: return null
        val certs = (if (s.hasMultipleSigners()) s.apkContentsSigners else s.signingCertificateHistory) ?: return null
        return certs.map { c ->
            MessageDigest.getInstance("SHA-256").digest(c.toByteArray()).joinToString("") { "%02x".format(it) }
        }.toSet().takeIf { it.isNotEmpty() }
    }

    // ---- PackageInstaller ----

    /** Abandon every session this app left open (a killed process, an earlier attempt). */
    fun cleanSessions(context: Context, keep: Int = -1) {
        val pi = context.packageManager.packageInstaller
        for (s in pi.mySessions) {
            if (s.sessionId == keep) continue
            if (s.appPackageName != context.packageName) continue // Face installs have independent sessions.
            Log.i(TAG, "abandoning leftover session ${s.sessionId} (active=${s.isActive} progress=${s.progress})")
            runCatching { pi.abandonSession(s.sessionId) }
        }
    }

    private fun install(context: Context, apk: File, target: Announcement, cfg: UpdateConfig) {
        val pi = context.packageManager.packageInstaller
        // Android answers for a session that is abandoned too. That is not this one's answer.
        update(context) { it.copy(sessionId = -1) }
        cleanSessions(context)
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(context.packageName)
            setSize(apk.length())
            if (Build.VERSION.SDK_INT >= 31) {
                setRequireUserAction(
                    if (cfg.unattended) PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED
                    else PackageInstaller.SessionParams.USER_ACTION_REQUIRED,
                )
            }
        }
        val id = pi.createSession(params)
        set(context, Phase.Installing, "Session $id: writing ${apk.length()} bytes") { it.copy(sessionId = id) }
        Log.i(TAG, "session $id created; requireUserAction=${if (Build.VERSION.SDK_INT >= 31) (if (cfg.unattended) "NOT_REQUIRED" else "REQUIRED") else "n/a (API ${Build.VERSION.SDK_INT})"} installer=${installerOf(context)}")
        var session: PackageInstaller.Session? = null
        try {
            val open = pi.openSession(id)
            session = open
            apk.inputStream().use { input ->
                open.openWrite("base.apk", 0, apk.length()).use { out ->
                    input.copyTo(out, 64 * 1024)
                    out.flush()
                    open.fsync(out)
                }
            }
            val status = Intent(context, InstallStatusReceiver::class.java)
                .setPackage(context.packageName)
                .putExtra(EXTRA_BUILD, target.build)
            // Mutable so the installer can add its status extras; explicit, so only our receiver gets it.
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
            val pending = PendingIntent.getBroadcast(context, id, status, flags)
            set(context, Phase.Installing, "Installing build #${target.build}")
            Log.i(TAG, "committing session $id for #${target.build}")
            open.commit(pending.intentSender)
            open.close()
            session = null
        } catch (t: Throwable) {
            Log.w(TAG, "session $id failed before commit: $t")
            runCatching { session?.abandon() }
            runCatching { pi.abandonSession(id) }
            if (t is IOException || t is SecurityException) throw t
            throw IOException(t.message ?: t.toString(), t)
        }
    }

    /** Who Android records as this app's installer: "adb"/shell, Play, or HookEcho itself. */
    fun installerOf(context: Context): String = runCatching {
        val i = context.packageManager.getInstallSourceInfo(context.packageName)
        i.installingPackageName ?: "unknown"
    }.getOrDefault("unknown")

    const val EXTRA_BUILD = "io.hookecho.update.BUILD"

    /** PackageInstaller's answer (from [InstallStatusReceiver]). */
    fun onStatus(context: Context, intent: Intent) {
        val code = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, Int.MIN_VALUE)
        val msg = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE).orEmpty()
        val session = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
        val build = intent.getLongExtra(EXTRA_BUILD, 0)
        val name = UpdatePolicy.statusName(code)
        Log.i(TAG, "status $name ($code) session $session build #$build: $msg")
        val text = if (msg.isBlank()) name else "$name: $msg"
        val st = load(context)
        if (session != st.sessionId) {
            Log.i(TAG, "session $session is not the current ${st.sessionId}; ignored")
            return
        }
        when (code) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                @Suppress("DEPRECATION")
                val confirm = if (Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
                else intent.getParcelableExtra(Intent.EXTRA_INTENT)
                confirmIntent = confirm
                val why = if (st.unattended) {
                    "Android asked for confirmation although unattended install was requested (installer of record: ${installerOf(context)})"
                } else {
                    "Confirm the install on the watch"
                }
                set(context, Phase.WaitingConfirm, why) { it.copy(lastStatus = code, lastStatusText = text) }
                if (confirm != null) notifyConfirm(context, confirm, build)
            }
            PackageInstaller.STATUS_SUCCESS -> {
                set(context, Phase.Updated, "Android installed build #$build") {
                    it.copy(lastStatus = code, lastStatusText = text, sessionId = -1, attempts = 0, lastError = "")
                }
                cancelNotification(context)
                cleanFiles(context)
            }
            else -> {
                val phase = UpdatePolicy.phaseFor(code)
                set(context, phase, "Android: $text") {
                    it.copy(
                        lastStatus = code, lastStatusText = text, lastError = text, sessionId = -1,
                        attempts = it.attempts + 1,
                        rejectedBuild = if (!UpdatePolicy.retryable(code)) build else it.rejectedBuild,
                    )
                }
                runCatching { if (session >= 0) context.packageManager.packageInstaller.abandonSession(session) }
                cancelNotification(context)
                if (!UpdatePolicy.retryable(code)) cleanFiles(context)
                else if (loadConfig(context).auto) UpdateWorker.enqueue(context, manual = false)
            }
        }
    }

    /** This app was replaced: by the updater, by adb, by anyone. */
    fun onReplaced(context: Context) {
        val have = installed(context)
        val st = load(context)
        Log.i(TAG, "package replaced: now ${have.label} code ${have.code}; was #${st.fromBuild}, target #${st.target?.build}, phase ${st.phase}; installer ${installerOf(context)}")
        if (st.target != null && st.target.build == have.build) {
            set(context, Phase.Updated, "Updated to #${have.build} from #${st.fromBuild}") {
                it.copy(sessionId = -1, attempts = 0, lastError = "", lastStatus = it.lastStatus ?: 0)
            }
        } else if (st.phase.active || st.phase == Phase.WaitingConfirm) {
            set(context, Phase.Idle, "Replaced by ${have.label}, not by the update to #${st.target?.build}") { it.copy(sessionId = -1) }
        } else {
            publish(context)
        }
        confirmIntent = null
        cancelNotification(context)
        cleanSessions(context)
        cleanFiles(context)
        // Bring the background work and the surfaces back: the update stopped the old process.
        val s = WatchSettings.load(context)
        runCatching { RefreshWorker.schedule(context, s.refreshMin) }
        runCatching { RefreshWorker.notifySurfaces(context) }
        runCatching { ForecastTile.refresh(context) }
    }

    /**
     * On app start: settle a state a killed process left behind. An active phase whose session
     * is gone was interrupted; with automatic sync on it is tried again.
     */
    fun resume(context: Context) {
        val st = settled(context, alone = false)
        loadConfig(context)
        val stale = System.currentTimeMillis() - st.updatedAt > UpdatePolicy.STALE_MS
        if (st.phase.active && stale && !sessionAlive(context, st)) {
            Log.i(TAG, "resume: ${st.phase} was interrupted")
            set(context, Phase.Failed, "Interrupted (${st.phase.label}); will try again") { it.copy(sessionId = -1) }
            if (config.value.auto) UpdateWorker.enqueue(context, manual = false)
        }
        if (st.phase == Phase.WaitingAuth && authorized(context)) UpdateWorker.enqueue(context, manual = false)
        pull(context)
        publish(context)
    }

    private fun cleanFiles(context: Context) {
        updatesDir(context).listFiles()?.forEach { it.delete() }
    }

    // ---- telling the phone ----

    /** Put this watch's update state and installed build on the Data Layer for the phone. */
    fun publish(context: Context) {
        runCatching {
            val have = installed(context)
            val st = _state.value
            val cfg = _config.value
            val status = st.toJson()
                .put("installed", JSONObject().put("build", have.build).put("sha", have.sha).put("code", have.code).put("version", have.version))
                .put("available", announced(context)?.build ?: 0)
                .put("auto", cfg.auto).put("unattended", cfg.unattended)
                .put("authorized", authorized(context))
                .put("sdk", Build.VERSION.SDK_INT).put("model", "${Build.MANUFACTURER} ${Build.MODEL}")
                .put("installer", installerOf(context))
            put(context, UpdateProtocol.PATH_STATUS, status.toString())
            put(
                context, UpdateProtocol.PATH_BUILD_INFO,
                JSONObject().put("side", "watch").put("build", have.build).put("sha", have.sha)
                    .put("code", have.code).put("version", have.version).toString(),
                side = "watch",
            )
        }.onFailure { Log.w(TAG, "publish failed: ${it.message}") }
    }

    private fun put(context: Context, path: String, json: String, side: String? = null) {
        val req = PutDataMapRequest.create(path).apply {
            dataMap.putString("json", json)
            side?.let { dataMap.putString("side", it) }
            dataMap.putLong("sent", System.currentTimeMillis())
        }.asPutDataRequest().setUrgent()
        Wearable.getDataClient(context.applicationContext).putDataItem(req)
            .addOnFailureListener { Log.w(TAG, "put $path failed: ${it.message}") }
    }

    // ---- notifications ----

    private fun canNotify(context: Context) = Build.VERSION.SDK_INT < 33 ||
        context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun channel(context: Context): NotificationManager? {
        val nm = context.getSystemService(NotificationManager::class.java) ?: return null
        if (nm.getNotificationChannel(CHANNEL) == null) {
            nm.createNotificationChannel(NotificationChannel(CHANNEL, "App updates", NotificationManager.IMPORTANCE_DEFAULT))
        }
        return nm
    }

    private fun notifyConfirm(context: Context, confirm: Intent, build: Long) {
        if (!canNotify(context)) {
            Log.w(TAG, "cannot post the confirmation notification (no permission); use Settings › Software updates")
            return
        }
        val nm = channel(context) ?: return
        val pi = PendingIntent.getActivity(
            context, 2, Intent(confirm).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        nm.notify(
            NOTIFY_ID,
            Notification.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_radar)
                .setContentTitle("Update HookEcho to #$build")
                .setContentText("Tap to confirm the install")
                .setContentIntent(pi)
                .setAutoCancel(true)
                .build(),
        )
    }

    private fun notifyAuthorization(context: Context) {
        if (!canNotify(context)) return
        val nm = channel(context) ?: return
        val pi = PendingIntent.getActivity(
            context, 3, authorizationIntent(context),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        nm.notify(
            NOTIFY_ID,
            Notification.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_radar)
                .setContentTitle("HookEcho update waiting")
                .setContentText("Allow HookEcho to install apps, once")
                .setContentIntent(pi)
                .setAutoCancel(true)
                .build(),
        )
    }

    private fun cancelNotification(context: Context) {
        context.getSystemService(NotificationManager::class.java)?.cancel(NOTIFY_ID)
    }

    private fun writeAtomic(f: File, text: String) {
        val tmp = File(f.parentFile, f.name + ".tmp")
        tmp.outputStream().use {
            it.write(text.toByteArray(Charsets.UTF_8))
            it.flush()
            it.fd.sync()
        }
        if (!tmp.renameTo(f)) {
            f.delete()
            tmp.renameTo(f)
        }
    }
}

/**
 * Runs [WatchUpdater.run] in the background: one at a time (unique work), with exponential backoff
 * for network trouble, never on a low battery, and only while charging when the user asked so.
 */
class UpdateWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        val manual = inputData.getBoolean(KEY_MANUAL, false)
        val source = inputData.getString(KEY_SOURCE) ?: "phone"
        return try {
            when (WatchUpdater.run(applicationContext, manual, source, runAttemptCount)) {
                WatchUpdater.Outcome.Done -> Result.success()
                WatchUpdater.Outcome.Retry ->
                    if (runAttemptCount + 1 >= MAX_RUNS) Result.success().also { Log.w(WatchUpdater.TAG, "worker: giving up after $MAX_RUNS runs") }
                    else Result.retry()
            }
        } catch (t: Throwable) {
            Log.e(WatchUpdater.TAG, "worker crashed", t)
            WatchUpdater.update(applicationContext) { it.copy(phase = Phase.Failed, message = "Updater error: $t", lastError = t.toString()) }
            WatchUpdater.publish(applicationContext)
            Result.failure()
        }
    }

    companion object {
        private const val NAME = "watch-self-update"
        private const val KEY_MANUAL = "manual"
        private const val KEY_SOURCE = "source"
        /** Runs of one request (deferrals included) before it stops: about a day of backoff. */
        private const val MAX_RUNS = 10

        fun enqueue(context: Context, manual: Boolean, source: String = "phone") {
            val cfg = WatchUpdater.loadConfig(context)
            val constraints = Constraints.Builder()
                .setRequiredNetworkType(NetworkType.CONNECTED)
                .setRequiresBatteryNotLow(!manual)
                .setRequiresCharging(!manual && cfg.chargingOnly)
                .build()
            val req = OneTimeWorkRequestBuilder<UpdateWorker>()
                .setConstraints(constraints)
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 2, TimeUnit.MINUTES)
                .setInputData(workDataOf(KEY_MANUAL to manual, KEY_SOURCE to source))
                .build()
            // A request by hand replaces a waiting automatic one; an automatic one never replaces
            // a run already queued or going (no double installs).
            WorkManager.getInstance(context).enqueueUniqueWork(
                NAME, if (manual) ExistingWorkPolicy.REPLACE else ExistingWorkPolicy.KEEP, req,
            )
            Log.i(WatchUpdater.TAG, "worker enqueued manual=$manual source=$source")
        }
    }
}

/** PackageInstaller's status for a committed session. */
class InstallStatusReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val pending = goAsync()
        Thread {
            try {
                WatchUpdater.onStatus(context.applicationContext, intent)
            } finally {
                pending.finish()
            }
        }.start()
    }
}

/** MY_PACKAGE_REPLACED: the new build is running. */
class PackageReplacedReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        val pending = goAsync()
        Thread {
            try {
                WatchUpdater.onReplaced(context.applicationContext)
            } finally {
                pending.finish()
            }
        }.start()
    }
}
