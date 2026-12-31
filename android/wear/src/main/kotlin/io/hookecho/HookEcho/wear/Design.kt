package io.hookecho.HookEcho.wear

import android.provider.Settings
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.ChipColors
import androidx.wear.compose.material.ChipDefaults
import androidx.wear.compose.material.Colors
import androidx.wear.compose.material.Icon
import androidx.wear.compose.material.LocalTextStyle
import androidx.wear.compose.material.MaterialTheme
import androidx.wear.compose.material.Typography

/**
 * The watch's design system: colour roles, type, motion and the few shared pieces drawn with them.
 * Screens and tiles name a role and never a hex value. Colours that ARE data (radar tables, NWS
 * warning colours, flood stages, model lines, detections) stay beside the data they describe.
 *
 * Selection amber means one thing: the crown or a finger is here. Nothing else is amber.
 */
internal object Ink {
    // As ARGB longs, because tiles paint bitmaps with android.graphics and charts store longs.
    const val TEXT = 0xFFF1EEE8
    const val QUIET = 0xFFA8B4C1
    const val ACCENT = 0xFF7CD4F2
    const val SELECT = 0xFFFFC65C
    const val CAUTION = 0xFFFF9645
    const val LINE = 0xFF2E3B49
    /** A bar or mark for an ordinary value, beside [ACCENT] for one past a threshold. */
    const val MUTED = 0xFF5F788F

    val surface = Color(0xFF10161D)
    val raised = Color(0xFF1C2630)
    val line = Color(LINE)
    val text = Color(TEXT)
    val quiet = Color(QUIET)
    val select = Color(SELECT)
    val onSelect = Color(0xFF181200)
    val good = Color(0xFF74E0A9)
    val caution = Color(CAUTION)
    val danger = Color(0xFFFF6B6B)
    val muted = Color(MUTED)
    /** Behind text over a map: dark enough for 4.5:1 over the brightest basemap or echo. */
    val plate = Color(0xE0080C11)
}

/** The accents a person can pick. None is amber (selection), or a warning's red. */
enum class Accent(val label: String, val argb: Long) {
    Sky("Sky", Ink.ACCENT),
    Mint("Mint", 0xFF77E3C4),
    Periwinkle("Periwinkle", 0xFFA9B8FF),
    Silver("Silver", 0xFFD3DAE2),
}

/** Milliseconds. All of these are interruptible, and all are zero under reduced motion. */
internal object Motion {
    const val SELECT = 130
    const val SCREEN = 180
}

internal data class Look(val accent: Accent = Accent.Sky, val compact: Boolean = false, val still: Boolean = false)

internal val LocalLook = staticCompositionLocalOf { Look() }

internal fun WatchSettings.look() = Look(accent, compact, still)

/** The accent colour in force. */
internal val accentColor: Color @Composable get() = Color(LocalLook.current.accent.argb)

@Composable
internal fun HookTheme(look: Look = Look(), content: @Composable () -> Unit) {
    val context = LocalContext.current
    // The system's own "remove animations" always wins over the app's switch.
    val systemStill = remember {
        runCatching { Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }.getOrDefault(false)
    }
    val accent = Color(look.accent.argb)
    val type = remember {
        Typography(
            title3 = TextStyle(fontSize = 15.sp, fontWeight = FontWeight.Medium),
            body1 = TextStyle(fontSize = 14.sp),
            body2 = TextStyle(fontSize = 13.sp),
            button = TextStyle(fontSize = 14.sp, fontWeight = FontWeight.Medium),
            caption1 = TextStyle(fontSize = 12.sp),
            caption2 = TextStyle(fontSize = 12.sp),
        )
    }
    MaterialTheme(
        colors = Colors(
            primary = accent, primaryVariant = accent, secondary = accent, secondaryVariant = accent,
            background = Color.Black, surface = Ink.surface, error = Ink.danger,
            onPrimary = Color(0xFF06141B), onSecondary = Color(0xFF06141B), onBackground = Ink.text,
            onSurface = Ink.text, onSurfaceVariant = Ink.quiet, onError = Color.Black,
        ),
        typography = type,
    ) {
        CompositionLocalProvider(LocalLook provides look.copy(still = look.still || systemStill), content = content)
    }
}

/** An ordinary list row's colours. */
@Composable
internal fun rowColors(): ChipColors =
    ChipDefaults.chipColors(backgroundColor = Ink.surface, contentColor = Ink.text, secondaryContentColor = Ink.quiet, iconColor = accentColor)

/** The one row on a screen that does something now, filled with the accent. */
@Composable
internal fun actionColors(): ChipColors {
    val ink = MaterialTheme.colors.onPrimary
    return ChipDefaults.chipColors(backgroundColor = accentColor, contentColor = ink, secondaryContentColor = ink.copy(alpha = .8f), iconColor = ink)
}

/** A screen's or section's title. Takes the place of the library's 48 dp ListHeader. */
@Composable
internal fun ListHeader(content: @Composable () -> Unit) {
    Box(
        Modifier.fillMaxWidth(.8f).padding(top = 8.dp, bottom = 2.dp).semantics { heading() },
        contentAlignment = Alignment.Center,
    ) {
        CompositionLocalProvider(
            LocalTextStyle provides TextStyle(color = Ink.quiet, fontSize = 13.sp, fontWeight = FontWeight.Medium, textAlign = TextAlign.Center),
            content = content,
        )
    }
}

/** Text over a map sits on one plate, so its lines read as a block and nothing behind shows through. */
@Composable
internal fun Plate(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier.background(Ink.plate, RoundedCornerShape(12.dp)).padding(horizontal = 9.dp, vertical = 3.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        content = content,
    )
}

/** A round map button: 34 dp drawn, 42 dp to touch, and always named for a screen reader. */
@Composable
internal fun GlyphButton(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    fill: Color = Ink.plate,
    tint: Color = Ink.text,
    count: String? = null,
) {
    Box(
        Modifier.size(42.dp).clip(CircleShape).clickable(role = Role.Button, onClick = onClick).semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(34.dp).background(fill, CircleShape), contentAlignment = Alignment.Center) {
            if (count == null) Icon(icon, null, Modifier.size(17.dp), tint)
            else Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Icon(icon, null, Modifier.size(13.dp), tint)
                androidx.wear.compose.material.Text(count, color = tint, fontSize = 10.sp, lineHeight = 11.sp, fontWeight = FontWeight.Medium)
            }
        }
    }
}

/**
 * How far a turn past the end has gone toward leaving: an amber arc growing over the top. It says
 * that carrying on goes back, before it does.
 */
@Composable
internal fun ExitArc(progress: Float) {
    if (progress <= 0f) return
    Canvas(Modifier.fillMaxSize()) {
        val stroke = 4.dp.toPx()
        val inset = 3.dp.toPx() + stroke / 2
        val sweep = 70f * progress.coerceAtMost(1f)
        drawArc(
            Ink.select, -90f - sweep / 2, sweep, false, Offset(inset, inset),
            Size(size.width - inset * 2, size.height - inset * 2), style = Stroke(stroke, cap = StrokeCap.Round),
        )
    }
}

/** A screen arriving: a short fade that never holds up a tap or the crown. */
@Composable
internal fun Arrive(key: Any, moves: Boolean = true, content: @Composable () -> Unit) {
    val still = LocalLook.current.still || !moves
    val shown = remember(key) { Animatable(if (still) 1f else 0f) }
    LaunchedEffect(shown) { shown.animateTo(1f, tween(Motion.SCREEN, easing = FastOutSlowInEasing)) }
    Box(Modifier.fillMaxSize().graphicsLayer {
        alpha = shown.value
        scaleX = .97f + .03f * shown.value
        scaleY = scaleX
    }) { content() }
}

/** The app's own line icons, on a 24-unit grid. Drawn here so no icon package is added. */
internal object Glyphs {
    private fun line(name: String, vararg paths: String) = ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f).apply {
        for (p in paths) addPath(
            addPathNodes(p), stroke = SolidColor(Color.White), strokeLineWidth = 2f,
            strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round,
        )
    }.build()

    private fun ring(x: Float, y: Float, r: Float) = "M${x - r} ${y}a$r $r 0 1 0 ${2 * r} 0a$r $r 0 1 0 ${-2 * r} 0"

    val Pause = line("Pause", "M9 6V18M15 6V18")
    val Play = line("Play", "M8 5.5L18.5 12L8 18.5Z")
    val Sliders = line("Settings", "M4 7H7M12 7H20M4 12H13M18 12H20M4 17H6M11 17H20", ring(9.5f, 7f, 2.5f), ring(15.5f, 12f, 2.5f), ring(8.5f, 17f, 2.5f))
    val Clock = line("Now", ring(12f, 12f, 8.5f), "M12 7.5V12L15 14")
    val Sweep = line("Radar", ring(12f, 12f, 8.5f), ring(12f, 12f, 3.5f), "M12 12L18 6")
    val Grid = line("Tools", "M4.5 4.5H10V10H4.5Z", "M14 4.5H19.5V10H14Z", "M4.5 14H10V19.5H4.5Z", "M14 14H19.5V19.5H14Z")
    val Warning = line("Warning", "M12 4L21 19.5H3Z", "M12 10V14", "M12 16.9V17")
}
