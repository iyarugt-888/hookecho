package io.hookecho.HookEcho.wear

import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.withStarted
import kotlinx.coroutines.delay

/**
 * [delay], and then for as long as the screen is not shown. Compose stops drawing a screen that is
 * covered or dark, but its effects keep running: a loop with a plain delay goes on waking the watch.
 * What came due meanwhile runs once, as soon as the screen is back. Never for a warning check.
 */
internal suspend fun Lifecycle.shownDelay(ms: Long) {
    delay(ms)
    withStarted { }
}

@Composable
internal fun screenLifecycle(): Lifecycle = LocalLifecycleOwner.current.lifecycle
