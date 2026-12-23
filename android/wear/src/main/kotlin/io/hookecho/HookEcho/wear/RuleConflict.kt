package io.hookecho.HookEcho.wear

import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.MaterialTheme
import androidx.wear.compose.material.Text
import io.hookecho.HookEcho.RuleSlot
import java.time.Instant

/** A save from the watch met a slot that had changed since it was opened. Neither rule is lost yet. */
class RuleConflict : CrownActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val index = intent.getIntExtra(SLOT, -1)
        val draft = intent.getStringExtra(RULE)?.let { WeatherRule.parse(it) }
        // A rule that no longer reads is not a request to clear the slot.
        if (index !in RuleStore.providers.indices || draft == null && intent.hasExtra(RULE)) return finish()
        setContent {
            MaterialTheme {
                var held by remember { mutableStateOf(RuleStore.slot(this, index)) }
                WeatherMenu("conflict-${held.rev}", conflictRows(index, held, draft, ::done) {
                    if (RuleStore.replace(this, index, draft, held.rev)) done() else held = RuleStore.slot(this, index)
                }, ::done)
            }
        }
    }

    /** Back to the editor, reading the slots again. */
    private fun done() {
        startActivity(Intent(this, RuleEditor::class.java).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP))
        finish()
    }

    companion object {
        private const val SLOT = "slot"
        private const val RULE = "rule"
        internal fun open(c: Context, index: Int, rule: WeatherRule?) = c.startActivity(
            Intent(c, RuleConflict::class.java).putExtra(SLOT, index).apply { rule?.let { putExtra(RULE, it.json()) } })
    }
}

internal fun conflictRows(index: Int, held: RuleSlot, draft: WeatherRule?, keep: () -> Unit, replace: () -> Unit) = buildList<Row> {
    val name = RuleStore.name(index)
    add { ListHeader { Text("$name changed") } }
    val rule = held.rule?.let { WeatherRule.parse(it) }
    val from = if (held.by == "phone") "phone" else "watch"
    val at = if (held.at > 0) " · " + WatchTime.date(Instant.ofEpochSecond(held.at)) else ""
    info(when {
        !held.known -> "It holds a rule this version cannot read. Update HookEcho to edit it."
        rule == null -> "It was cleared on the $from$at."
        else -> "Now ${rule.title} · ${rule.metric.label}, from the $from$at."
    })
    pick("Keep it", "Drop my edit", keep)
    pick(if (draft == null) "Clear anyway" else "Replace it",
        draft?.let { "With ${it.title} · ${it.metric.label}" } ?: "Remove the rule", replace)
}
