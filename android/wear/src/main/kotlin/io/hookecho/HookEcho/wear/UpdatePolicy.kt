package io.hookecho.HookEcho.wear

import org.json.JSONObject

/**
 * The watch updater's rules, without Android: what the phone's announcement says, which build may
 * replace which, where a build's files are, and whether a downloaded APK is the one asked for.
 * [WatchUpdater] does the I/O and the PackageInstaller session around these.
 */
object UpdateProtocol {
    /** Bumped when the announcement's meaning changes; a watch ignores versions it does not know. */
    const val VERSION = 1

    /** Phone → watch, a persistent DataItem: the build now installed on the phone. */
    const val PATH_UPDATE = "/hookecho/update"
    /** Watch → phone, a persistent DataItem per watch: where its update stands. */
    const val PATH_STATUS = "/hookecho/update-status"
    /** Each side's installed build (DataItem), shown on the other side's settings. */
    const val PATH_BUILD_INFO = "/hookecho/build-info"
    /** Phone → watch, a message: "check" (read the announcement again) or "retry". */
    const val PATH_COMMAND = "/hookecho/update-command"

    const val PACKAGE = "io.hookecho.HookEcho"
    const val VARIANT = "wear"
    const val REPO = "iyarugt-888/hookecho"
    const val APK = "HookEcho-wsv3-wearos.apk"

    /** CI publishes each build's files on a release of its own, never replaced. */
    fun buildTag(build: Long) = "wsv3-build-$build"

    fun apkUrl(build: Long) = "https://github.com/$REPO/releases/download/${buildTag(build)}/$APK"
    fun manifestUrl(build: Long) = "https://github.com/$REPO/releases/download/${buildTag(build)}/build.json"

    /** The rolling release's build.json: only to learn the newest build number (the test action). */
    const val LATEST_MANIFEST = "https://github.com/$REPO/releases/download/wsv3-latest/build.json"

    /** Hosts a download may be on, the redirects to GitHub's asset storage included. */
    val HOSTS = setOf("github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com")

    private val SHA1 = Regex("[0-9a-f]{40}")
    private val SHA256 = Regex("[0-9a-f]{64}")

    fun isSha(s: String) = SHA1.matches(s)
    fun isSha256(s: String) = SHA256.matches(s)
}

/** A build the watch is asked to install: from the phone's announcement, or the test action. */
data class Announcement(
    val build: Long,
    val sha: String,
    val version: String = "",
    /** Android versionCode of the phone build; informational (equal codes are normal). */
    val code: Long = 0,
    /** SHA-256 of the matching watch APK, as the phone's own build recorded it; "" if unknown. */
    val wearSha256: String = "",
    val protocol: Int = UpdateProtocol.VERSION,
    /** When the phone announced it, epoch ms. */
    val at: Long = 0,
) {
    val shortSha: String get() = sha.take(7)

    fun toJson(): JSONObject = JSONObject()
        .put("protocol", protocol).put("build", build).put("sha", sha).put("version", version)
        .put("code", code).put("wear_sha256", wearSha256).put("at", at)

    companion object {
        /** The announcement in [json], or null if it is not one this watch can act on. */
        fun parse(json: String): Announcement? = runCatching { from(JSONObject(json)) }.getOrNull()

        fun from(o: JSONObject): Announcement? {
            val protocol = o.optInt("protocol", -1)
            if (protocol != UpdateProtocol.VERSION) return null
            val build = o.optLong("build", 0)
            val sha = o.optString("sha").lowercase()
            val wear = o.optString("wear_sha256").lowercase()
            if (build <= 0 || !UpdateProtocol.isSha(sha)) return null
            if (wear.isNotEmpty() && !UpdateProtocol.isSha256(wear)) return null
            return Announcement(
                build, sha, o.optString("version").take(40), o.optLong("code", 0), wear, protocol, o.optLong("at", 0),
            )
        }
    }
}

/** What this watch has installed. [build] 0 is a local (non-CI) build. */
data class Installed(val build: Long, val sha: String, val code: Long, val version: String = "") {
    val label: String get() = if (build <= 0) "local build $version" else "#$build · ${sha.take(7)} · $version"
}

/** Where an update stands; [label] is what the settings say. */
enum class Phase(val label: String, val active: Boolean = false) {
    Idle("Idle"),
    UpToDate("Up to date"),
    Available("Update available"),
    DevBuild("Local build"),
    Deferred("Deferred"),
    WaitingAuth("Waiting for authorization"),
    Downloading("Downloading", true),
    Verifying("Verifying APK", true),
    Installing("Installing", true),
    WaitingConfirm("Waiting for system confirmation"),
    Updated("Successfully updated"),
    Rejected("Installation rejected"),
    Failed("Failed"),
}

/** The persisted updater state: survives process death and the package being replaced. */
data class UpdateState(
    val phase: Phase = Phase.Idle,
    val message: String = "",
    val target: Announcement? = null,
    /** "phone" or "test" (the newest CI build, from the settings' test action). */
    val source: String = "phone",
    val sessionId: Int = -1,
    /** Failed download or install attempts at [target], reset by a new target or a manual retry. */
    val attempts: Int = 0,
    /** When an attempt last started, epoch ms. */
    val lastAttempt: Long = 0,
    /** The last PackageInstaller status code, and its text ("" until there is one). */
    val lastStatus: Int? = null,
    val lastStatusText: String = "",
    val lastError: String = "",
    /** A build Android refused (or the user cancelled): not retried by itself. */
    val rejectedBuild: Long = 0,
    /** The build installed when the attempt started. */
    val fromBuild: Long = 0,
    /** Whether the attempt asked Android for an install without user action. */
    val unattended: Boolean = false,
    val updatedAt: Long = 0,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("phase", phase.name).put("message", message)
        .put("target", target?.toJson() ?: JSONObject.NULL)
        .put("source", source).put("session", sessionId).put("attempts", attempts)
        .put("last_attempt", lastAttempt)
        .put("last_status", lastStatus ?: JSONObject.NULL).put("last_status_text", lastStatusText)
        .put("last_error", lastError).put("rejected_build", rejectedBuild).put("from_build", fromBuild)
        .put("unattended", unattended).put("updated_at", updatedAt)

    companion object {
        fun parse(json: String?): UpdateState = runCatching {
            val o = JSONObject(json!!)
            UpdateState(
                phase = runCatching { Phase.valueOf(o.optString("phase")) }.getOrDefault(Phase.Idle),
                message = o.optString("message"),
                target = o.optJSONObject("target")?.let { Announcement.from(it) },
                source = o.optString("source", "phone"),
                sessionId = o.optInt("session", -1),
                attempts = o.optInt("attempts", 0),
                lastAttempt = o.optLong("last_attempt", 0),
                lastStatus = if (o.isNull("last_status")) null else o.optInt("last_status"),
                lastStatusText = o.optString("last_status_text"),
                lastError = o.optString("last_error"),
                rejectedBuild = o.optLong("rejected_build", 0),
                fromBuild = o.optLong("from_build", 0),
                unattended = o.optBoolean("unattended", false),
                updatedAt = o.optLong("updated_at", 0),
            )
        }.getOrDefault(UpdateState())
    }
}

/** The opt-in switches, all off until the user turns them on. */
data class UpdateConfig(
    /** Act on the phone's announcements without being asked. */
    val auto: Boolean = false,
    /** Ask Android to install without user action (API 31+), where it allows it. */
    val unattended: Boolean = false,
    /** Install automatically only while charging. */
    val chargingOnly: Boolean = false,
    /** Let a CI build replace a local (developer) build. */
    val allowOverDev: Boolean = false,
)

/** Facts read from a downloaded APK file before it is installed. */
data class ArchiveFacts(
    val packageName: String?,
    val versionCode: Long,
    /** The io.hookecho.variant meta-data: "wear" for the watch build. */
    val variant: String?,
    /** The io.hookecho.build meta-data, "build-N". */
    val build: String?,
    /** The io.hookecho.sha meta-data, "sha-<40 hex>". */
    val sha: String?,
    /** Declares android.hardware.type.watch. */
    val watchFeature: Boolean,
    /** Its signing certificates (rotation history included); null if unreadable. */
    val signers: Set<String>?,
)

object UpdatePolicy {
    /** Automatic attempts at one build before the updater stops until asked again. */
    const val MAX_ATTEMPTS = 4
    /** An active phase older than this was interrupted (process killed, watch rebooted). */
    const val STALE_MS = 30 * 60_000L
    /** Largest file it will download, bytes: the watch APK is about 5 MB. */
    const val MAX_APK = 64L * 1024 * 1024
    const val MAX_MANIFEST = 64L * 1024

    sealed class Decision {
        data class Install(val why: String) : Decision()
        data class Skip(val phase: Phase, val why: String) : Decision()
    }

    /**
     * Whether to install [target] over [installed]. [manual]: the user asked (settings), which
     * passes the attempt limit, an earlier refusal and "automatic sync off", but never allows an
     * older build or one built from a different commit under the same number.
     */
    fun decide(
        installed: Installed,
        target: Announcement,
        state: UpdateState,
        cfg: UpdateConfig,
        manual: Boolean,
        now: Long,
    ): Decision {
        val n = target.build
        if (installed.build <= 0 && !cfg.allowOverDev) {
            return Decision.Skip(Phase.DevBuild, "This is a local build; CI build #$n is not installed over it (allow it in settings)")
        }
        if (installed.build > 0 && n < installed.build) {
            return Decision.Skip(Phase.UpToDate, "Build #$n is older than this watch's #${installed.build}; not downgrading")
        }
        if (n == installed.build) {
            return if (installed.sha.isEmpty() || installed.sha == target.sha) {
                Decision.Skip(Phase.UpToDate, "Build #$n is installed")
            } else {
                Decision.Skip(Phase.Rejected, "Build #$n here is commit ${installed.sha.take(7)}, the phone's is ${target.shortSha}")
            }
        }
        val same = state.target?.build == n
        if (same && state.phase.active && now - state.updatedAt < STALE_MS) {
            return Decision.Skip(state.phase, "Already updating to #$n")
        }
        // One prompt is enough: another run would take it away and ask again.
        if (same && !manual && state.phase == Phase.WaitingConfirm) return Decision.Skip(state.phase, state.message)
        if (!manual) {
            if (!cfg.auto) return Decision.Skip(Phase.Available, "Build #$n is available; automatic sync is off")
            if (state.rejectedBuild == n) {
                return Decision.Skip(Phase.Rejected, "Build #$n was refused; retry it from settings")
            }
            if (same && state.attempts >= MAX_ATTEMPTS) {
                return Decision.Skip(Phase.Failed, "Stopped after ${state.attempts} attempts at #$n; retry from settings")
            }
        }
        return Decision.Install(if (manual) "Asked from settings" else "Phone runs build #$n")
    }

    /**
     * The problem with a published build.json for [target], or null if it names that build: the
     * same run number and commit, and a SHA-256 for the watch APK that agrees with the phone's.
     * Returns the expected APK hash as the second value.
     */
    fun checkManifest(json: String, target: Announcement): Pair<String?, String> {
        val o = runCatching { JSONObject(json) }.getOrNull() ?: return "build.json is not JSON" to ""
        val build = o.optLong("build", 0)
        val sha = o.optString("sha").lowercase()
        val apk = o.optJSONObject("assets")?.optString(UpdateProtocol.APK)?.lowercase().orEmpty()
        return when {
            build != target.build -> "build.json is for build #$build, not #${target.build}" to ""
            sha != target.sha -> "build.json is commit ${sha.take(7)}, not ${target.shortSha}" to ""
            !UpdateProtocol.isSha256(apk) -> "build.json has no SHA-256 for ${UpdateProtocol.APK}" to ""
            target.wearSha256.isNotEmpty() && target.wearSha256 != apk ->
                "The release's watch APK (${apk.take(12)}…) is not the one the phone was built with (${target.wearSha256.take(12)}…)" to ""
            else -> null to apk
        }
    }

    /** The newest build in the rolling release's build.json, as an announcement (test action). */
    fun latestFromManifest(json: String, now: Long): Announcement? = runCatching {
        val o = JSONObject(json)
        val apk = o.optJSONObject("assets")?.optString(UpdateProtocol.APK)?.lowercase().orEmpty()
        Announcement.from(
            JSONObject().put("protocol", UpdateProtocol.VERSION).put("build", o.optLong("build"))
                .put("sha", o.optString("sha").lowercase()).put("version", o.optString("version"))
                .put("wear_sha256", apk).put("at", now),
        )
    }.getOrNull()

    /** The problem with a downloaded APK, or null if it is the watch build of [target] and installable. */
    fun checkArchive(a: ArchiveFacts?, target: Announcement, installed: Installed, ours: Set<String>?): String? = when {
        a == null -> "Android cannot read the downloaded APK"
        a.packageName != UpdateProtocol.PACKAGE -> "The APK is ${a.packageName}, not ${UpdateProtocol.PACKAGE}"
        a.variant != UpdateProtocol.VARIANT || !a.watchFeature -> "The APK is not the Wear OS build (variant ${a.variant ?: "none"})"
        a.build != "build-${target.build}" -> "The APK is ${a.build ?: "an unnumbered build"}, not build-${target.build}"
        a.sha != "sha-${target.sha}" -> "The APK was built from ${a.sha?.removePrefix("sha-")?.take(7) ?: "an unknown commit"}, not ${target.shortSha}"
        a.versionCode < installed.code -> "The APK's version code ${a.versionCode} is lower than the installed ${installed.code}"
        a.signers.isNullOrEmpty() -> "The APK's signature cannot be read"
        ours.isNullOrEmpty() -> "This app's own signature cannot be read"
        (a.signers intersect ours).isEmpty() -> "The APK is signed with a different key than the installed app"
        else -> null
    }

    /** Whether a download from [url] may be followed: https on a GitHub release host only. */
    fun allowedUrl(url: String): Boolean = runCatching {
        val u = java.net.URI(url)
        u.scheme == "https" && u.host in UpdateProtocol.HOSTS && u.userInfo == null && (u.port == -1 || u.port == 443)
    }.getOrDefault(false)

    /** PackageInstaller status codes, by their public values (PackageInstaller.STATUS_*). */
    fun statusName(code: Int): String = when (code) {
        -1 -> "PENDING_USER_ACTION"
        0 -> "SUCCESS"
        1 -> "FAILURE"
        2 -> "FAILURE_BLOCKED"
        3 -> "FAILURE_ABORTED"
        4 -> "FAILURE_INVALID"
        5 -> "FAILURE_CONFLICT"
        6 -> "FAILURE_STORAGE"
        7 -> "FAILURE_INCOMPATIBLE"
        8 -> "FAILURE_TIMEOUT"
        else -> "STATUS_$code"
    }

    /** The phase a final PackageInstaller status leaves the update in. */
    fun phaseFor(code: Int): Phase = when (code) {
        0 -> Phase.Updated
        -1 -> Phase.WaitingConfirm
        // Generic failure, storage and timeout can pass; the rest will fail the same way again.
        1, 6, 8 -> Phase.Failed
        else -> Phase.Rejected
    }

    /** Whether the updater may try again by itself after [code]. */
    fun retryable(code: Int): Boolean = code == 1 || code == 6 || code == 8

    /** "4.2 of 5.0 MB". */
    fun progress(done: Long, total: Long): String {
        fun mb(b: Long) = String.format(java.util.Locale.ROOT, "%.1f", b / 1_048_576.0)
        return if (total > 0) "${mb(done)} of ${mb(total)} MB" else "${mb(done)} MB"
    }
}
