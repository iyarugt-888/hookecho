package io.hookecho.HookEcho.wear

import android.content.Context
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Chip
import androidx.wear.compose.material.ChipDefaults
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text
import java.time.Duration
import java.time.Instant

/** The Software updates rows' data and actions; the defaults do nothing (off-device renders). */
data class UpdateUi(
    val state: UpdateState = UpdateState(),
    val config: UpdateConfig = UpdateConfig(),
    val installed: String = "",
    val phoneBuild: String? = null,
    val available: Announcement? = null,
    val authorized: Boolean = false,
    /** null while unknown (not asked yet). */
    val phoneConnected: Boolean? = null,
    val sdk: Int = 30,
    val now: Long = System.currentTimeMillis(),
    val setConfig: (UpdateConfig) -> Unit = {},
    val authorize: () -> Unit = {},
    val check: () -> Unit = {},
    val retry: () -> Unit = {},
    val confirm: () -> Unit = {},
    val testLatest: () -> Unit = {},
)

/** "Waiting for authorization · Allow HookEcho…" — the state line, with the phone link first when it is down. */
fun updateStatusText(u: UpdateUi): String {
    val base = if (u.state.message.isBlank()) u.state.phase.label else "${u.state.phase.label} · ${u.state.message}"
    return if (u.phoneConnected == false) "Phone disconnected · $base" else base
}

/** "12 min ago", "never". */
fun agoText(ms: Long, now: Long): String {
    if (ms <= 0) return "never"
    val m = Duration.between(Instant.ofEpochMilli(ms), Instant.ofEpochMilli(now)).toMinutes().coerceAtLeast(0)
    return when {
        m < 1 -> "just now"
        m < 90 -> "$m min ago"
        m < 48 * 60 -> "${m / 60} h ago"
        else -> "${m / 1440} d ago"
    }
}

/** Settings › Software updates (experimental). */
fun updateRows(u: UpdateUi): List<Row> {
    val c = u.config
    val rows = mutableListOf<Row>(
        { ListHeader { Text("Software updates") } },
        { ValueChip("Status · experimental", updateStatusText(u), u.check) },
    )
    if (u.state.phase == Phase.WaitingConfirm) {
        rows += {
            CrownChip(
                onClick = u.confirm,
                label = { Text("Confirm install") },
                secondaryLabel = { Text("Android asked to confirm") },
                colors = ChipDefaults.primaryChipColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
    rows += listOf<Row>(
        { Toggle("Sync updates with phone", c.auto) { u.setConfig(c.copy(auto = it)) } },
        {
            Toggle(if (u.sdk >= 31) "Unattended install" else "Unattended (needs Wear OS 4)", c.unattended) {
                u.setConfig(c.copy(unattended = it))
            }
        },
        {
            ValueChip(
                "Grant install permission",
                if (u.authorized) "Granted" else "Not granted · tap to allow once",
                u.authorize,
            )
        },
        { Toggle("Only while charging", c.chargingOnly) { u.setConfig(c.copy(chargingOnly = it)) } },
        { ValueChip("Check for updates now", "Reads the phone's build", u.check) },
        { ValueChip("Retry pending update", u.state.target?.let { "Build #${it.build}" } ?: "Nothing pending", u.retry) },
        { ValueChip("Watch build", u.installed.ifEmpty { "unknown" }) {} },
        { ValueChip("Phone build", u.phoneBuild ?: "Not heard yet") {} },
        {
            ValueChip(
                "Available watch build",
                u.available?.let { "#${it.build} · ${it.shortSha}" } ?: "None announced",
                u.check,
            )
        },
        { ValueChip("Last attempt", agoText(u.state.lastAttempt, u.now)) {} },
        {
            ValueChip(
                "Last installer status",
                u.state.lastStatus?.let { u.state.lastStatusText.ifEmpty { UpdatePolicy.statusName(it) } } ?: "none yet",
            ) {}
        },
        { ValueChip("Last error", u.state.lastError.ifEmpty { "none" }) {} },
        { ValueChip("Test: newest CI build", "Same pipeline, newest published build", u.testLatest) },
        { Toggle("Allow over local build", c.allowOverDev) { u.setConfig(c.copy(allowOverDev = it)) } },
        {
            Text(
                "Downloads only this app's own CI builds from GitHub, checks SHA-256, package, " +
                    "build and signing key, then asks Android to install. Android decides whether it " +
                    "needs your confirmation.",
                fontSize = 10.sp,
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
            )
        },
    )
    return rows
}

/** The live [UpdateUi] for the settings screen, refreshed while it is shown. */
@Composable
fun rememberUpdateUi(context: Context): UpdateUi {
    val state by WatchUpdater.state.collectAsState()
    val config by WatchUpdater.config.collectAsState()
    var phone by remember { mutableStateOf<Boolean?>(null) }
    var tick by remember { mutableStateOf(0) }
    LaunchedEffect(Unit) {
        WatchUpdater.load(context)
        WatchUpdater.loadConfig(context)
        runCatching {
            com.google.android.gms.wearable.Wearable.getNodeClient(context).connectedNodes
                .addOnSuccessListener { phone = it.isNotEmpty() }
                .addOnFailureListener { phone = false }
        }
    }
    // Re-read the permission and ages now and then: the user may come back from the system page.
    LaunchedEffect(Unit) {
        while (true) {
            kotlinx.coroutines.delay(3000)
            tick++
        }
    }
    // Reading tick makes this recompose every few seconds.
    val now = if (tick >= 0) System.currentTimeMillis() else 0L
    return UpdateUi(
        state = state,
        config = config,
        installed = WatchUpdater.installed(context).let { it.label + " · code " + it.code },
        phoneBuild = WatchUpdater.phoneBuild(context),
        available = WatchUpdater.announced(context),
        authorized = WatchUpdater.authorized(context),
        phoneConnected = phone,
        sdk = android.os.Build.VERSION.SDK_INT,
        now = now,
        setConfig = { WatchUpdater.saveConfig(context, it) },
        authorize = { runCatching { context.startActivity(WatchUpdater.authorizationIntent(context)) } },
        check = { WatchUpdater.checkNow(context) },
        retry = { WatchUpdater.retry(context) },
        confirm = { if (!WatchUpdater.confirm(context)) WatchUpdater.retry(context) },
        testLatest = { WatchUpdater.testLatest(context) },
    )
}
