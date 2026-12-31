package io.hookecho.HookEcho.wear

import android.view.HapticFeedbackConstants
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.CompactChip
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text

/** "Normal" while nothing is changed, else what was. */
internal fun crownText(t: CrownTuning): String = listOfNotNull(
    CrownTuning.GAIN_NAMES[t.sensitivity].takeIf { t.sensitivity != 1 }?.let { "$it sensitivity" },
    CrownTuning.WINDOW_NAMES[t.reversal].takeIf { t.reversal != 1 }?.let { "$it reversal" },
    t.haptics.label.takeIf { t.haptics != CrownHaptics.Normal }?.let { "Vibration ${it.lowercase()}" },
    "Touch rim".takeIf { t.rim },
    "Rock to select".takeIf { t.gesture },
).joinToString(" · ").ifEmpty { "Normal" }

/**
 * The calibration list. [draft] is what is being tried and [saved] what is kept: nothing is kept
 * until Keep, and leaving puts [saved] back.
 */
internal fun crownRows(
    draft: CrownTuning,
    saved: CrownTuning,
    practice: String,
    suggested: CrownTuning?,
    change: (CrownTuning) -> Unit,
    keep: () -> Unit,
    practise: () -> Unit,
) = buildList<Row> {
    add { ListHeader { Text("Crown") } }
    if (suggested != null && suggested != draft) pick("Use what fits", crownText(suggested)) { change(suggested) }
    pick("Sensitivity", CrownTuning.GAIN_NAMES[draft.sensitivity]) {
        change(draft.copy(sensitivity = (draft.sensitivity + 1) % CrownTuning.GAINS.size))
    }
    pick("Vibration", draft.haptics.label) {
        change(draft.copy(haptics = CrownHaptics.entries[(draft.haptics.ordinal + 1) % CrownHaptics.entries.size]))
    }
    pick("Turn by touch", if (draft.rim) "On · draw along the rim" else "Off") { change(draft.copy(rim = !draft.rim)) }
    pick("Rock to select", if (draft.gesture) "On · turns after a rest start later" else "Off · tap to select") {
        change(draft.copy(gesture = !draft.gesture))
    }
    if (draft.gesture) pick("Reversal time", CrownTuning.WINDOW_NAMES[draft.reversal]) {
        change(draft.copy(reversal = (draft.reversal + 1) % CrownTuning.WINDOWS.size))
    }
    pick("Practise rocking", practice, practise)
    if (draft != saved) {
        pick("Keep", crownText(draft), keep)
        pick("Undo", "Back to ${crownText(saved)}") { change(saved) }
    } else info("Changes are tried here first. Nothing is kept until you say so.")
    if (draft != CrownTuning()) pick("Defaults", "How it came") { change(CrownTuning()) }
    info("Rocking: rest, then turn clockwise, back, clockwise. It selects the outlined row or opens the map's menu. " +
        "Tapping a row and holding the map always do the same.")
}

private val tuningSaver = listSaver<CrownTuning, Any>(
    { listOf(it.sensitivity, it.reversal, it.haptics.name, it.rim, it.gesture) },
    { CrownTuning(it[0] as Int, it[1] as Int, CrownHaptics.saved(it[2] as String), it[3] as Boolean, it[4] as Boolean) },
)

@Composable
internal fun CrownLab(settings: WatchSettings, update: (WatchSettings) -> Unit, back: () -> Unit) {
    var draft by rememberSaveable(stateSaver = tuningSaver) { mutableStateOf(settings.crown) }
    val saved by rememberUpdatedState(settings.crown)
    val practice = remember { CrownPractice() }
    var worked by remember { mutableIntStateOf(0) }
    var suggested by remember { mutableStateOf<CrownTuning?>(null) }
    var practising by remember { mutableStateOf(false) }
    SideEffect { CrownTune.now = draft }
    DisposableEffect(Unit) { onDispose { CrownTune.now = saved } }
    if (practising) {
        CrownPracticeScreen(practice, worked, { worked++ }) {
            practice.finish()
            // Fitting the gesture to a hand is asking for it.
            suggested = practice.suggestion(draft)?.copy(gesture = true)
            practising = false
        }
        return
    }
    val done = practice.tries.size
    WeatherMenu("crown", crownRows(
        draft, saved,
        if (done == 0) "Try the gesture safely" else "$worked of $done recognised",
        suggested, { draft = it }, { update(settings.copy(crown = draft)) }, { practising = true },
    ), back, back = true)
}

/** Takes the whole crown, so a practice turn moves nothing and closes nothing. */
@Composable
private fun CrownPracticeScreen(practice: CrownPractice, worked: Int, hit: () -> Unit, done: () -> Unit) {
    val view = LocalView.current
    val recognised by rememberUpdatedState(hit)
    var last by remember { mutableStateOf("Rest, then clockwise, back, clockwise") }
    var shaped by remember { mutableIntStateOf(practice.tries.count { it.shaped }) }
    BackHandler(onBack = done)
    DisposableEffect(Unit) {
        val gesture = CrownGesture { CrownTune.now.window }
        val h: (Float) -> Unit = { px ->
            val t = System.nanoTime() / 1_000_000
            practice.feed(px / CrownTune.now.gain, t)
            val before = gesture.phase
            val r = gesture.feed(px, t)
            shaped = practice.tries.count { it.shaped }
            last = when {
                r.select -> "Recognised"
                gesture.phase == 1 -> "Clockwise…"
                gesture.phase == 2 -> "…and back…"
                before != 0 -> "Too slow, or too far"
                else -> "Turning"
            }
            if (gesture.phase == 2 && before != 2) view.crownBuzz(HapticFeedbackConstants.CLOCK_TICK)
            if (r.select) {
                view.crownBuzz(HapticFeedbackConstants.CONFIRM)
                recognised()
            }
        }
        CrownBus.push(h)
        onDispose { CrownBus.remove(h) }
    }
    Column(
        Modifier.fillMaxSize().background(Color.Black).padding(horizontal = 26.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(last, fontSize = 16.sp, textAlign = TextAlign.Center)
        Text(
            "$worked recognised" + if (shaped < CrownPractice.NEEDED) " · ${CrownPractice.NEEDED} tries to fit it to you" else "",
            fontSize = 12.sp, color = Ink.quiet, textAlign = TextAlign.Center,
        )
        CompactChip(onClick = done, label = { Text("Done") })
    }
}
