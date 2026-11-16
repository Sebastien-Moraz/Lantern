// Tokens of the "Lantern" design (same as the desktop app) and the building blocks of
// the TV interface: everything is driven with the remote's D-pad, so every control
// shows clearly when it has the focus.
package app.lantern.tv.ui

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.painter.ColorPainter
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import app.lantern.tv.App
import app.lantern.tv.Screen
import app.lantern.tv.jellyfin.Item
import coil3.compose.AsyncImage

/** Background of pages. */
val BG = Color(0xFF0A0C0F)

/** Panels, dialogs. */
val S1 = Color(0xFF12151A)

/** Fields, image placeholders. */
val S2 = Color(0xFF1A1E25)

/** Secondary button. */
val S3 = Color(0xFF242A33)
val LINE = Color(0xFF2B313B)
val T1 = Color(0xFFF3F5F7)
val T2 = Color(0xFFAEB5C0)
val T3 = Color(0xFF8891A0)
val ERR = Color(0xFFFF6170)

/** Logo orange. */
val LANTERN = Color(0xFFFF8C2B)
val ACCENT = Color(0xFF3FD0F2)

/** Margin around the pages: TV sets crop the edges of the picture ("overscan"). */
val EDGE = 48.dp

private var figtree: FontFamily? = null

/** Figtree, read from the app's assets (shared with the desktop app). */
@Composable
fun figtree(): FontFamily {
    figtree?.let { return it }
    val assets = LocalContext.current.assets
    return FontFamily(
        Font("Figtree-Regular.ttf", assets, FontWeight.Normal),
        Font("Figtree-Medium.ttf", assets, FontWeight.Medium),
        Font("Figtree-SemiBold.ttf", assets, FontWeight.SemiBold),
        Font("Figtree-Bold.ttf", assets, FontWeight.Bold),
        Font("Figtree-ExtraBold.ttf", assets, FontWeight.ExtraBold),
    ).also { figtree = it }
}

@Composable
fun Txt(
    text: String,
    modifier: Modifier = Modifier,
    size: TextUnit = 14.sp,
    color: Color = T1,
    weight: FontWeight = FontWeight.Normal,
    maxLines: Int = Int.MAX_VALUE,
    lineHeight: TextUnit = TextUnit.Unspecified,
    align: TextAlign = TextAlign.Start,
) {
    BasicText(
        text = text,
        modifier = modifier,
        style = TextStyle(
            color = color,
            fontSize = size,
            fontWeight = weight,
            fontFamily = figtree(),
            lineHeight = lineHeight,
            textAlign = align,
        ),
        maxLines = maxLines,
        overflow = TextOverflow.Ellipsis,
    )
}

/**
 * Remembers which control of `screen` has the focus (`key`), and gives it back when
 * the screen is shown again. `default`: takes the focus when nothing had it.
 */
@Composable
fun Modifier.screenFocus(screen: Screen, key: String, default: Boolean = false, version: Any? = null): Modifier {
    val requester = remember { FocusRequester() }
    // (`version`: the screen's data, the focus is given again when it is reloaded)
    LaunchedEffect(key, version) {
        if (screen.focusKey == key || (screen.focusKey == null && default)) {
            runCatching { requester.requestFocus() }
        }
    }
    return this.focusRequester(requester).onFocusChanged {
        // a screen being replaced by another one still sees its focus move, when the
        // focused control is removed: only the screen on display records it
        if (!it.isFocused || App.stack.lastOrNull() !== screen) return@onFocusChanged
        // shown again: the system first gives the focus to the first control of the
        // screen, which must not replace the one to give it back to
        if (key == screen.focusKey) screen.restoring = false
        if (!screen.restoring || screen.focusKey == null) screen.focusKey = key
    }
}

/** A control the remote can reach: grows and gets a white border when focused. */
@Composable
fun Focusable(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    shape: Shape = RoundedCornerShape(10.dp),
    scale: Float = 1.06f,
    onFocus: () -> Unit = {},
    content: @Composable BoxScope.(focused: Boolean) -> Unit,
) {
    var focused by remember { mutableStateOf(false) }
    val zoom by animateFloatAsState(if (focused) scale else 1f, tween(140), label = "focus")
    Box(
        modifier = modifier
            .zIndex(if (focused) 1f else 0f)
            .onFocusChanged {
                if (it.isFocused && !focused) onFocus()
                focused = it.isFocused
            }
            .graphicsLayer {
                scaleX = zoom
                scaleY = zoom
            }
            .clip(shape)
            .then(if (focused) Modifier.border(2.dp, T1, shape) else Modifier)
            .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClick = onClick),
        content = { content(focused) },
    )
}

/** Button: white when focused. `primary`: accent color otherwise. */
@Composable
fun PillButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    primary: Boolean = false,
    onFocus: () -> Unit = {},
) {
    Focusable(onClick, modifier, RoundedCornerShape(8.dp), scale = 1.04f, onFocus = onFocus) { focused ->
        val (bg, fg) = when {
            focused -> T1 to Color(0xFF0A0C0F)
            primary -> ACCENT to Color(0xFF04181E)
            else -> Color(0x26FFFFFF) to T1
        }
        Box(Modifier.background(bg).padding(horizontal = 18.dp, vertical = 9.dp)) {
            Txt(text, size = 14.sp, color = fg, weight = FontWeight.SemiBold, maxLines = 1)
        }
    }
}

/**
 * Text field: pressing OK on it opens the on-screen keyboard. The arrows leave the
 * field (a text field would otherwise keep them for its cursor): up and down always,
 * left and right once the cursor is at that end of the text.
 */
@Composable
fun Field(
    value: String,
    onChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
    password: Boolean = false,
    url: Boolean = false,
    onDone: () -> Unit = {},
) {
    var focused by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(8.dp)
    val focus = LocalFocusManager.current
    // (the text with its cursor; `value` may also be changed from outside)
    var field by remember { mutableStateOf(TextFieldValue(value, TextRange(value.length))) }
    if (field.text != value) field = TextFieldValue(value, TextRange(value.length))
    BasicTextField(
        value = field,
        onValueChange = {
            field = it
            if (it.text != value) onChange(it.text)
        },
        singleLine = true,
        textStyle = TextStyle(color = T1, fontSize = 16.sp, fontFamily = figtree()),
        cursorBrush = SolidColor(ACCENT),
        visualTransformation = if (password) PasswordVisualTransformation() else VisualTransformation.None,
        keyboardOptions = KeyboardOptions(
            keyboardType = when {
                password -> KeyboardType.Password
                url -> KeyboardType.Uri
                else -> KeyboardType.Text
            },
            imeAction = ImeAction.Done,
        ),
        keyboardActions = KeyboardActions(onDone = { onDone() }),
        modifier = modifier
            .onFocusChanged { focused = it.isFocused }
            .onPreviewKeyEvent {
                val direction = when (it.key) {
                    Key.DirectionUp -> FocusDirection.Up
                    Key.DirectionDown -> FocusDirection.Down
                    Key.DirectionLeft if field.selection.max == 0 -> FocusDirection.Left
                    Key.DirectionRight if field.selection.min == field.text.length -> FocusDirection.Right
                    else -> return@onPreviewKeyEvent false
                }
                if (it.type == KeyEventType.KeyDown) focus.moveFocus(direction)
                true
            },
        decorationBox = { inner ->
            Box(
                Modifier
                    .fillMaxWidth()
                    .background(S2, shape)
                    .border(2.dp, if (focused) T1 else LINE, shape)
                    .padding(horizontal = 14.dp, vertical = 11.dp),
            ) {
                if (value.isEmpty()) Txt(placeholder, size = 16.sp, color = T3, maxLines = 1)
                inner()
            }
        },
    )
}

/** Turning arc: something is loading. */
@Composable
fun Spinner(modifier: Modifier = Modifier, size: Dp = 44.dp) {
    val turn by rememberInfiniteTransition(label = "spin")
        .animateFloat(0f, 360f, infiniteRepeatable(tween(900, easing = LinearEasing)), label = "angle")
    Canvas(modifier.size(size)) {
        val w = this.size.minDimension / 9
        drawArc(
            T1,
            startAngle = turn,
            sweepAngle = 270f,
            useCenter = false,
            topLeft = Offset(w, w),
            size = Size(this.size.width - 2 * w, this.size.height - 2 * w),
            style = Stroke(w, cap = StrokeCap.Round),
        )
    }
}

/** Centered message (loading, error, nothing to show). */
@Composable
fun Notice(text: String, modifier: Modifier = Modifier, error: Boolean = false) {
    Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Txt(text, size = 16.sp, color = if (error) ERR else T2, align = TextAlign.Center, modifier = Modifier.padding(EDGE))
    }
}

/** Thin progress bar at the bottom of a card. */
@Composable
private fun BoxScope.CardProgress(progress: Float?) {
    if (progress == null) return
    Box(
        Modifier
            .align(Alignment.BottomStart)
            .fillMaxWidth()
            .height(4.dp)
            .background(Color(0x99000000)),
    ) {
        Box(Modifier.fillMaxHeight().fillMaxWidth(progress.coerceIn(0f, 1f)).background(ACCENT))
    }
}

/** Small check mark in the corner of a card: already watched. */
@Composable
private fun BoxScope.PlayedMark(item: Item) {
    if (!item.played) return
    Canvas(
        Modifier
            .align(Alignment.TopEnd)
            .padding(6.dp)
            .size(18.dp)
            .background(ACCENT, RoundedCornerShape(50)),
    ) {
        val s = size.minDimension
        val stroke = Stroke(s * 0.12f, cap = StrokeCap.Round)
        drawLine(Color(0xFF04181E), Offset(s * 0.28f, s * 0.52f), Offset(s * 0.44f, s * 0.68f), stroke.width, stroke.cap)
        drawLine(Color(0xFF04181E), Offset(s * 0.44f, s * 0.68f), Offset(s * 0.73f, s * 0.35f), stroke.width, stroke.cap)
    }
}

private val PLACEHOLDER = ColorPainter(S2)

/**
 * Image filling a card; a plain surface while it loads or when there is none (drawn in
 * its place, not under it: every layer of a card is filled again at each frame of a scroll).
 */
@Composable
private fun CardImage(url: String?) {
    AsyncImage(
        url,
        null,
        Modifier.fillMaxSize(),
        placeholder = PLACEHOLDER,
        error = PLACEHOLDER,
        fallback = PLACEHOLDER,
        contentScale = ContentScale.Crop,
    )
}

val POSTER_W = 112.dp
val LANDSCAPE_W = 204.dp

/** Portrait poster with its title. */
@Composable
fun PosterCard(item: Item, modifier: Modifier = Modifier, onFocus: () -> Unit = {}, onClick: () -> Unit) {
    Column(modifier.width(POSTER_W)) {
        Focusable(onClick, Modifier.size(POSTER_W, POSTER_W * 1.5f), onFocus = onFocus) {
            CardImage(App.client.posterUrl(item))
            PlayedMark(item)
            CardProgress(item.progress)
        }
        Spacer(Modifier.height(8.dp))
        Txt(item.name, size = 12.sp, color = T2, weight = FontWeight.Medium, maxLines = 1)
    }
}

/** Landscape card (episode, item in progress): image, title, second line. */
@Composable
fun LandscapeCard(
    item: Item,
    title: String,
    subtitle: String?,
    modifier: Modifier = Modifier,
    onFocus: () -> Unit = {},
    onClick: () -> Unit,
) {
    Column(modifier.width(LANDSCAPE_W)) {
        Focusable(onClick, Modifier.size(LANDSCAPE_W, LANDSCAPE_W * 9 / 16), onFocus = onFocus) {
            CardImage(App.client.landscapeUrl(item))
            PlayedMark(item)
            CardProgress(item.progress)
        }
        Spacer(Modifier.height(8.dp))
        Txt(title, size = 12.sp, color = T1, weight = FontWeight.Medium, maxLines = 1)
        if (subtitle != null) Txt(subtitle, size = 11.sp, color = T3, maxLines = 1)
    }
}

/** "1 h 42 min", "24 min". */
fun fmtRuntime(secs: Double): String {
    val min = (secs / 60).toInt()
    return if (min >= 60) "${min / 60} h ${"%02d".format(min % 60)} min" else "$min min"
}

/** "1:02:03", "4:05". */
fun fmtTime(secs: Double): String {
    val s = secs.toLong().coerceAtLeast(0)
    return if (s >= 3600) "%d:%02d:%02d".format(s / 3600, s / 60 % 60, s % 60) else "%d:%02d".format(s / 60, s % 60)
}

/** Line of facts under a title: year, rating, duration, resolution… */
@Composable
fun MetaLine(parts: List<String>, modifier: Modifier = Modifier) {
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        parts.forEachIndexed { i, p ->
            if (i > 0) Txt("·", size = 13.sp, color = T3)
            Txt(p, size = 13.sp, color = T2, weight = FontWeight.Medium, maxLines = 1)
        }
    }
}
