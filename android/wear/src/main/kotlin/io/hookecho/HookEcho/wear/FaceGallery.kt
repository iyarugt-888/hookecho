package io.hookecho.HookEcho.wear

import android.graphics.BitmapFactory
import android.os.Build
import android.os.Bundle
import androidx.activity.compose.setContent
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.wear.compose.material.*
import io.hookecho.HookEcho.FaceCatalog

internal fun faceRows(
    face: FaceCatalog,
    installed: String?,
    allowed: Boolean,
    current: FaceState?,
    action: () -> Unit,
    cancel: () -> Unit,
): List<Row> = buildList {
    add {
        val assets = LocalContext.current.assets
        val preview = remember(face) {
            assets.open(face.key + ".png").use { BitmapFactory.decodeStream(it).asImageBitmap() }
        }
        BoxWithConstraints {
            Image(preview, face.title, Modifier.size(minOf(82.dp, maxWidth * 0.40f)))
        }
    }
    add {
        val title = when {
            current?.confirm != null -> "Confirm " + face.title
            current?.busy == true -> "Preparing " + face.title
            !allowed -> "Allow installs"
            installed != null -> "Reinstall " + face.title
            else -> "Install " + face.title
        }
        val detail = when {
            installed != null -> face.title + " " + installed + " installed"
            !allowed -> face.title + " · Wear OS"
            else -> face.detail
        }
        ValueChip(title, detail, action)
    }
    if (current != null) {
        add { Text(current.text, textAlign = TextAlign.Center) }
        if (current.busy && current.session >= 0)
            add { ValueChip("Cancel setup", face.title, cancel) }
    }
    if (installed != null) add {
        Text("Hold your dial → Add → HookEcho " + face.title + " → Customize", textAlign = TextAlign.Center)
    }
}

class FaceGallery : CrownActivity() {
    private var refresh by mutableIntStateOf(0)

    override fun onResume() {
        super.onResume()
        refresh++
        CrownBus.quiet()
    }

    private fun message(text: String) =
        android.widget.Toast.makeText(this, text, android.widget.Toast.LENGTH_SHORT).show()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val first = intent.getStringExtra("face") ?: FaceInstall.state.value?.face?.key
        val faces = FaceCatalog.values().sortedByDescending { it.key == first }
        setContent {
            MaterialTheme {
                val state by FaceInstall.state.collectAsState()
                val rows = mutableListOf<Row>({ ListHeader { Text("Watch faces") } })
                if (Build.VERSION.SDK_INT < 34) {
                    rows.add { Text("Requires Wear OS 5 or newer") }
                } else {
                    val allowed = remember(refresh) { WatchUpdater.authorized(this) }
                    for (face in faces) {
                        val installed = remember(refresh, state) {
                            runCatching { packageManager.getPackageInfo(face.pkg, 0).versionName }.getOrNull()
                        }
                        val current = state?.takeIf { it.face == face }
                        rows += faceRows(face, installed, allowed, current, action = {
                            runCatching {
                                when {
                                    current?.confirm != null -> startActivity(current.confirm)
                                    state?.busy == true -> message("Finish the pending installation")
                                    !allowed -> startActivity(WatchUpdater.authorizationIntent(this))
                                    else -> FaceInstall.start(this, face)
                                }
                            }.onFailure { message("System setup unavailable") }
                        }, cancel = { current?.let { FaceInstall.cancel(this, it) } })
                    }
                }
                rows.add { ValueChip("Done", "Close gallery") { finish() } }
                SwipeToDismissBox(onDismissed = { finish() }) { background ->
                    if (!background) WatchList(rows, centre = 2)
                }
            }
        }
    }
}
