// Tokens of the "Lantern" design (same as the desktop app) and the building blocks of
// the TV interface: everything is driven with the remote's D-pad, so every control
// shows clearly when it has the focus.
package app.lantern.tv.ui

import coil3.transform.RoundedCornersTransformation
import coil3.request.transformations
import coil3.request.ImageRequest
import coil3.compose.LocalPlatformContext
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.painter.Painter
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.animation.EnterExitState
import androidx.compose.animation.AnimatedVisibilityScope
import android.graphics.Canvas as AndroidCanvas
import android.graphics.Paint as AndroidPaint
import coil3.size.Size as CoilSize
import android.graphics.Bitmap
import android.graphics.LinearGradient
import android.graphics.Shader
import androidx.core.graphics.createBitmap
import androidx.compose.ui.graphics.toArgb
import coil3.size.pxOrElse
import coil3.transform.Transformation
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
import androidx.compose.foundation.combinedClickable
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.withFrameNanos
import androidx.compose.foundation.relocation.bringIntoViewRequester
import kotlinx.coroutines.launch
import kotlin.math.roundToInt
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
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
import androidx.compose.foundation.gestures.BringIntoViewSpec
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.gestures.LocalBringIntoViewSpec
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import app.lantern.tv.App
import app.lantern.tv.Screen
import app.lantern.tv.decimal
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.Person
import coil3.compose.AsyncImage
import app.lantern.tv.jellyfin.userAvatarUrl
import app.lantern.tv.jellyfin.Session
import app.lantern.tv.tr
import coil3.request.CachePolicy
import androidx.compose.foundation.shape.CircleShape

/** Background of pages. */
val BG = Color(0xFF0A0C0F)

/** Side navigation. */
val S0 = Color(0xFF0E1115)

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
val WARN = Color(0xFFF5B83D)

/** Logo orange. */
val LANTERN = Color(0xFFFF8C2B)
/** Accents on offer, as on the desktop: cyan (default), red, orange, lime, purple, pink, white. */
val ACCENTS = listOf(0x3FD0F2, 0xE50914, 0xFF7A3D, 0xC8F03C, 0xA78BFA, 0xFF6FB5, 0xF3F5F7)

/** Accent chosen in the settings (progress, main button, selection, badges). */
val ACCENT: Color get() = Color(0xFF000000 or App.accent.toLong())

/** Text and icons placed on the accent: dark on a light accent, white on a dark one. */
val ON_ACCENT: Color get() = if (ACCENT.luminance() > 0.3f) Color(0xFF04181E) else Color.White

/** Margin around the pages: TV sets crop the edges of the picture ("overscan"). */
val EDGE = 48.dp

/** Left margin of a page's content, after the side navigation. */
val PAGE_X = 28.dp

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
    minLines: Int = 1,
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
        minLines = minLines,
        overflow = TextOverflow.Ellipsis,
    )
}

/**
 * Remembers which control of `screen` has the focus (`key`), and gives it back when
 * the screen is shown again. `default`: takes the focus when nothing had it. `row`: the row
 * it is in, which gives it the focus back too (see `entersOn`).
 */
@Composable
fun Modifier.screenFocus(screen: Screen, key: String, default: Boolean = false, version: Any? = null, row: String? = null): Modifier {
    val requester = remember { FocusRequester() }
    DisposableEffect(screen, key) {
        screen.controls[key] = requester
        onDispose { if (screen.controls[key] === requester) screen.controls.remove(key) }
    }
    // (`version`: the screen's data, the focus is given again when it is reloaded)
    LaunchedEffect(key, version, screen.returns) {
        // (a screen kept under the player does not take the focus from it)
        if (App.stack.lastOrNull() !== screen) return@LaunchedEffect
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
        if (!screen.restoring || screen.focusKey == null) {
            screen.focusKey = key
            if (row != null) screen.lastInRow[row] = key
        }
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
    // (false: the content is already shaped, as card images are, see `CardImage`)
    clipContent: Boolean = true,
    /** OK held down. */
    onLongClick: (() -> Unit)? = null,
    content: @Composable BoxScope.(focused: Boolean) -> Unit,
) {
    var focused by remember { mutableStateOf(false) }
    val zoom = animateFloatAsState(if (focused) scale else 1f, tween(140), label = "focus")
    Box(
        modifier = modifier
            .zIndex(if (focused) 1f else 0f)
            .onFocusChanged {
                if (it.isFocused && !focused) onFocus()
                focused = it.isFocused
            }
            .graphicsLayer {
                // (read at drawing time: the animation does not recompose the control)
                scaleX = zoom.value
                scaleY = zoom.value
            }
            .then(if (clipContent) Modifier.clip(shape) else Modifier)
            .then(if (focused) Modifier.border(2.dp, T1, shape) else Modifier)
            .then(
                remember { MutableInteractionSource() }.let { source ->
                    if (onLongClick == null) Modifier.clickable(interactionSource = source, indication = null, onClick = onClick)
                    else Modifier.combinedClickable(interactionSource = source, indication = null, onLongClick = onLongClick, onClick = onClick)
                },
            ),
        content = { content(focused) },
    )
}

/**
 * Button (40 high, as on the desktop), with an optional icon: white when focused,
 * otherwise the accent (`primary`) or a light veil.
 */
@Composable
fun PillButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    primary: Boolean = false,
    icon: Icon? = null,
    onFocus: () -> Unit = {},
) {
    Focusable(onClick, modifier, RoundedCornerShape(8.dp), scale = 1.05f, onFocus = onFocus) { focused ->
        val (bg, fg) = when {
            focused -> T1 to BG
            primary -> ACCENT to ON_ACCENT
            else -> Color(0x24FFFFFF) to T1
        }
        Row(
            Modifier.height(40.dp).background(bg).padding(start = if (icon != null) 15.dp else 18.dp, end = 18.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icon != null) IconView(icon, 17.dp, fg)
            Txt(text, size = 14.sp, color = fg, weight = FontWeight.Bold, maxLines = 1)
        }
    }
}

/** Filter chip ("Non vus", genres): accent when on, white when focused. */
@Composable
fun Chip(text: String, on: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier, icon: Icon? = null, badge: Int = 0) {
    val shape = RoundedCornerShape(50)
    Focusable(onClick, modifier, shape, scale = 1.06f) { focused ->
        val (bg, fg) = when {
            focused -> T1 to BG
            on -> ACCENT to ON_ACCENT
            else -> Color.Transparent to T2
        }
        Row(
            Modifier
                .height(32.dp)
                .background(bg)
                .then(if (!focused && !on) Modifier.border(1.dp, LINE, shape) else Modifier)
                .padding(horizontal = 13.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icon != null) IconView(icon, 15.dp, fg)
            Txt(text, size = 13.sp, color = fg, weight = FontWeight.SemiBold, maxLines = 1)
            // (a number in the accent, 0: none)
            if (badge > 0) {
                Box(Modifier.height(20.dp).widthIn(min = 20.dp).background(ACCENT, shape).padding(horizontal = 6.dp), Alignment.Center) {
                    Txt("$badge", size = 11.sp, color = ON_ACCENT, weight = FontWeight.ExtraBold, maxLines = 1)
                }
            }
        }
    }
}

/** Small capitals above a title ("REPRENDRE"). */
@Composable
fun Overline(text: String, color: Color = ACCENT, modifier: Modifier = Modifier) {
    Txt(text.uppercase(), modifier, size = 11.sp, color = color, weight = FontWeight.ExtraBold, maxLines = 1)
}

/** Title of a section or a row (18, bold). */
@Composable
fun SectionTitle(text: String, modifier: Modifier = Modifier) {
    Txt(text, modifier, size = 17.sp, weight = FontWeight.Bold, maxLines = 1)
}

/** Genre tag: 24 high, 10 % white. */
@Composable
fun Tag(text: String) {
    Box(Modifier.height(24.dp).background(Color(0x1AFFFFFF), RoundedCornerShape(50)).padding(horizontal = 10.dp), Alignment.Center) {
        Txt(text, size = 12.sp, weight = FontWeight.SemiBold, maxLines = 1)
    }
}

/** Progress bar (4 high) on a rail of `track`. */
@Composable
fun ProgressBar(fraction: Float, modifier: Modifier = Modifier, track: Color = Color(0x40FFFFFF)) {
    Box(modifier.height(4.dp).background(track, RoundedCornerShape(50))) {
        Box(Modifier.fillMaxHeight().fillMaxWidth(fraction.coerceIn(0f, 1f)).background(ACCENT, RoundedCornerShape(50)))
    }
}

/** The same for a bar that moves all the time: `fraction` is read when drawing, nothing is recomposed. */
@Composable
fun MovingBar(fraction: () -> Float, modifier: Modifier = Modifier, track: Color = Color(0x40FFFFFF)) {
    Box(
        modifier.height(4.dp).drawBehind {
            val round = CornerRadius(size.height / 2)
            drawRoundRect(track, cornerRadius = round)
            drawRoundRect(ACCENT, size = Size(size.width * fraction().coerceIn(0f, 1f), size.height), cornerRadius = round)
        },
    )
}

/**
 * Title of a page as its logo, the text standing in for it while it loads and if it cannot be.
 * Both take the same place (`height`): nothing moves when the logo arrives.
 */
@Composable
fun LogoTitle(logo: String, height: Dp, width: Dp, title: @Composable () -> Unit) = key(logo) {
    var loaded by remember { mutableStateOf(false) }
    Box(Modifier.heightIn(min = height), Alignment.BottomStart) {
        // (looked at when drawing: a logo already in memory shows at once, without the text before it)
        Box(Modifier.drawWithContent { if (!loaded) drawContent() }) { title() }
        AsyncImage(
            logo,
            null,
            Modifier.height(height).width(width),
            contentScale = ContentScale.Fit,
            alignment = Alignment.BottomStart,
            onSuccess = { loaded = true },
        )
    }
}

/** "38 % · reste 1 h 59 min" for an item being watched. */
fun leftText(item: Item): String? {
    val p = item.progress ?: return null
    val left = item.runtimeSecs?.let { (it - item.resumeSecs).coerceAtLeast(0.0) } ?: return null
    val percent = (p * 100).toInt()
    return tr("$percent % · reste ${fmtRuntime(left)}", "$percent% · ${fmtRuntime(left)} left")
}

/** Progress bar and what is left ("38 % · reste 24 min"), under a title. */
@Composable
fun ProgressLine(item: Item, width: Dp = 220.dp) {
    val text = remember(item) { leftText(item) } ?: return
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        ProgressBar(item.progress ?: 0f, Modifier.width(width))
        Txt(text, size = 12.sp, color = T2, weight = FontWeight.SemiBold, maxLines = 1)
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
    icon: Icon? = null,
    onDone: () -> Unit = {},
) {
    var focused by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(8.dp)
    val focus = LocalFocusManager.current
    val view = LocalView.current
    // (the text with its cursor; `value` may also be changed from outside)
    var field by remember { mutableStateOf(TextFieldValue(value, TextRange(value.length))) }
    LaunchedEffect(value) {
        if (field.text != value) field = TextFieldValue(value, TextRange(value.length))
    }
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
                if (it.type == KeyEventType.KeyDown && focus.moveFocus(direction)) {
                    view.playMoveSound(direction, it.nativeKeyEvent.repeatCount > 0)
                }
                true
            },
        decorationBox = { inner ->
            Box(
                Modifier
                    .fillMaxWidth()
                    .background(S2, shape)
                    .border(2.dp, if (focused) T1 else LINE, shape)
                    .padding(start = if (icon != null) 12.dp else 14.dp, end = 14.dp, top = 11.dp, bottom = 11.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (icon != null) {
                        IconView(icon, 18.dp, if (focused) T1 else T3)
                        Spacer(Modifier.width(10.dp))
                    }
                    Box(Modifier.weight(1f)) {
                        if (value.isEmpty()) Txt(placeholder, size = 16.sp, color = T3, maxLines = 1)
                        inner()
                    }
                }
            }
        },
    )
}

/** Turning arc: something is loading. */
@Composable
fun Spinner(modifier: Modifier = Modifier, size: Dp = 44.dp) {
    val turn = rememberInfiniteTransition(label = "spin")
        .animateFloat(0f, 360f, infiniteRepeatable(tween(900, easing = LinearEasing)), label = "angle")
    Canvas(modifier.size(size)) {
        val w = this.size.minDimension / 9
        drawArc(
            T1,
            startAngle = turn.value,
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

/** Short message at the top of the screen, over whatever is shown. */
@Composable
fun BoxScope.Toast(text: String) {
    Box(
        Modifier
            .align(Alignment.TopCenter)
            .padding(top = 24.dp)
            .background(Color(0xF212151A), RoundedCornerShape(8.dp))
            .border(1.dp, LINE, RoundedCornerShape(8.dp))
            .padding(horizontal = 16.dp, vertical = 10.dp),
    ) {
        Txt(text, size = 14.sp, weight = FontWeight.Medium, maxLines = 1)
    }
}

/** Progress bar at the bottom of a card image, 8 from the edges (as on the desktop). */
@Composable
private fun BoxScope.CardProgress(progress: Float?) {
    if (progress == null) return
    ProgressBar(progress, Modifier.align(Alignment.BottomStart).padding(8.dp).fillMaxWidth(), Color(0x52FFFFFF))
}

/** Number of unwatched episodes (accent), or a check mark once watched, in the corner of a card. */
@Composable
private fun BoxScope.CardBadge(item: Item) {
    val unplayed = item.userData?.unplayedItemCount?.takeIf { it > 0 && item.kind == "Series" }
    val corner = Modifier.align(Alignment.TopEnd).padding(7.dp)
    if (unplayed != null) {
        Box(corner.height(22.dp).widthIn(min = 22.dp).background(ACCENT, RoundedCornerShape(50)).padding(horizontal = 6.dp), Alignment.Center) {
            Txt("$unplayed", size = 11.sp, color = ON_ACCENT, weight = FontWeight.ExtraBold, maxLines = 1)
        }
    } else if (item.played && item.progress == null) {
        Box(corner.size(22.dp).background(Color(0xA8000000), RoundedCornerShape(50)), Alignment.Center) {
            IconView(Icon.Check, 13.dp, T1)
        }
    }
}

private val CARD_RADIUS = 8.dp
private val CARD_SHAPE = RoundedCornerShape(CARD_RADIUS)

/** Plain rounded surface of a card without its image. */
private class CardSurface(private val radius: Float) : Painter() {
    override val intrinsicSize = Size.Unspecified
    override fun DrawScope.onDraw() = drawRoundRect(S2, cornerRadius = CornerRadius(radius))
}

/**
 * Image filling a card; a plain surface while it loads or when there is none (drawn in
 * its place, not under it: every layer of a card is filled again at each frame of a scroll).
 * Its rounded corners are cut in the image when it loads: clipping each card instead cost
 * the graphics chip 3 ms a frame (out of 10) on a page of posters.
 */
@Composable
internal fun CardImage(url: String?) {
    val radius = with(LocalDensity.current) { CARD_RADIUS.toPx() }
    val context = LocalPlatformContext.current
    val surface = remember(radius) { CardSurface(radius) }
    AsyncImage(
        remember(url, radius) { ImageRequest.Builder(context).data(url).transformations(RoundedCornersTransformation(radius)).build() },
        null,
        Modifier.fillMaxSize(),
        placeholder = surface,
        error = surface,
        fallback = surface,
        contentScale = ContentScale.Crop,
    )
}

val POSTER_W = 118.dp
val LANDSCAPE_W = 204.dp

/** Second line of a card: "Série · 2019", "S01E06 · Titre", the year. */
fun cardSubtitle(item: Item, withKind: Boolean = false): String = buildList {
    if (withKind) {
        when (item.kind) {
            "Movie" -> add(tr("Film", "Movie"))
            "Series" -> add(tr("Série", "Series"))
            "Episode" -> add(tr("Épisode", "Episode"))
        }
    }
    if (item.kind == "Episode") {
        item.episodeCode?.let { add(it) }
        if (!withKind) add(item.name)
    } else {
        item.productionYear?.let { add("$it") }
    }
}.joinToString(" · ")

/**
 * A card focused is scrolled into view whole, with its texts under the picture: otherwise
 * only the picture is, and its title and year may stay hidden at the bottom of the screen.
 * Returns the modifier of the card and what to call once it has the focus.
 */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun wholeCard(onFocus: () -> Unit): Pair<Modifier, () -> Unit> {
    val requester = remember { androidx.compose.foundation.relocation.BringIntoViewRequester() }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    return Modifier.bringIntoViewRequester(requester) to {
        onFocus()
        scope.launch { withFrameNanos { }; runCatching { requester.bringIntoView() } }
    }
}

/** The Menu key opens the menu of a card, as holding OK down on it does. */
private fun Modifier.menuKey(onMenu: (() -> Unit)?): Modifier = if (onMenu == null) this else onPreviewKeyEvent {
    if (it.key != Key.Menu) return@onPreviewKeyEvent false
    if (it.type == KeyEventType.KeyDown && it.nativeKeyEvent.repeatCount == 0) onMenu()
    true
}

/** Portrait poster, its title and a second line (year). `onMenu`: OK held down, or the Menu key. */
@Composable
fun PosterCard(
    item: Item,
    modifier: Modifier = Modifier,
    width: Dp = POSTER_W,
    withKind: Boolean = false,
    onFocus: () -> Unit = {},
    onMenu: (() -> Unit)? = null,
    onClick: () -> Unit,
) {
    val (whole, focused) = wholeCard(onFocus)
    val url = remember(item) { App.client.posterUrl(item) }
    // among titles of all kinds (search), an episode is told apart by its series
    val series = item.seriesName?.takeIf { withKind && item.kind == "Episode" }
    val sub = remember(item, withKind) {
        if (series != null) listOfNotNull(item.episodeCode, item.name).joinToString(" · ") else cardSubtitle(item, withKind)
    }
    Column(modifier.then(whole).menuKey(onMenu).width(width)) {
        Focusable(onClick, Modifier.size(width, width * 1.5f), CARD_SHAPE, onFocus = focused, clipContent = false, onLongClick = onMenu) {
            CardImage(url)
            // no poster: the title in capitals (real posters already carry it)
            if (url == null) {
                Txt(
                    item.name.uppercase(),
                    Modifier.align(Alignment.BottomStart).padding(10.dp),
                    size = 13.sp,
                    weight = FontWeight.ExtraBold,
                    lineHeight = 15.sp,
                    maxLines = 4,
                )
            }
            CardBadge(item)
            CardProgress(item.progress.takeIf { item.kind != "Series" })
        }
        Spacer(Modifier.height(8.dp))
        Txt(series ?: item.name, size = 13.sp, color = T1, weight = FontWeight.SemiBold, maxLines = 1)
        if (sub.isNotEmpty()) Txt(sub, size = 12.sp, color = T3, maxLines = 1)
    }
}

/**
 * Avatar of an account, over its initials: these stay when it has none and while it loads.
 */
@Composable
fun Avatar(session: Session, maxWidth: Int = 200) {
    val url = userAvatarUrl(session, maxWidth) ?: return
    val context = LocalPlatformContext.current
    val request = remember(url) {
        ImageRequest.Builder(context).data(url)
            // without a tag the picture may change behind the same address: not kept on disk
            .diskCachePolicy(if (session.primaryImageTag != null) CachePolicy.ENABLED else CachePolicy.DISABLED)
            .build()
    }
    AsyncImage(request, null, Modifier.fillMaxSize().clip(CircleShape), contentScale = ContentScale.Crop)
}

/** Portrait of an actor or a director (their initials without one), name and role. */
@Composable
fun PersonCard(person: Person, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val (whole, focused) = wholeCard {}
    Column(modifier.then(whole).width(PERSON_W + 16.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Focusable(onClick, Modifier.size(PERSON_W), RoundedCornerShape(50), onFocus = focused) {
            Box(Modifier.fillMaxSize().background(S2), Alignment.Center) {
                val url = App.client.personUrl(person)
                if (url != null) {
                    AsyncImage(url, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alignment = Alignment.TopCenter)
                } else {
                    Txt(initials(person.name), size = 24.sp, color = T2, weight = FontWeight.ExtraBold)
                }
            }
        }
        Spacer(Modifier.height(8.dp))
        Txt(person.name, size = 13.sp, color = T1, weight = FontWeight.SemiBold, maxLines = 1)
        val role = if (person.kind == "Director") tr("Réalisation", "Director") else person.role.orEmpty()
        if (role.isNotEmpty()) Txt(role, size = 12.sp, color = T3, maxLines = 1)
    }
}

private val PERSON_W = 92.dp

/** "John Krasinski" → "JK". */
fun initials(name: String): String =
    name.split(' ').filter { it.isNotEmpty() }.let { w -> listOfNotNull(w.firstOrNull(), w.drop(1).lastOrNull()) }
        .joinToString("") { it.take(1).uppercase() }

/** Landscape card (episode, item in progress): image, title, second line. `onMenu`: as for `PosterCard`. */
@Composable
fun LandscapeCard(
    item: Item,
    title: String,
    subtitle: String?,
    modifier: Modifier = Modifier,
    onFocus: () -> Unit = {},
    onMenu: (() -> Unit)? = null,
    onClick: () -> Unit,
) {
    val (whole, focused) = wholeCard(onFocus)
    val url = remember(item) { App.client.landscapeUrl(item) }
    Column(modifier.then(whole).menuKey(onMenu).width(LANDSCAPE_W)) {
        Focusable(onClick, Modifier.size(LANDSCAPE_W, LANDSCAPE_W * 9 / 16), CARD_SHAPE, onFocus = focused, clipContent = false, onLongClick = onMenu) {
            CardImage(url)
            CardBadge(item)
            CardProgress(item.progress.takeIf { item.kind != "Series" })
        }
        Spacer(Modifier.height(8.dp))
        Txt(title, size = 13.sp, color = T1, weight = FontWeight.SemiBold, maxLines = 1)
        if (subtitle != null) Txt(subtitle, size = 12.sp, color = T3, maxLines = 1)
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

/** Line of facts under a title: year, duration, resolution…, then the rating with a star. */
@Composable
fun MetaLine(parts: List<String>, modifier: Modifier = Modifier, rating: Float? = null) {
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        parts.forEachIndexed { i, p ->
            if (i > 0) Txt("·", size = 13.sp, color = T3)
            Txt(p, size = 13.sp, color = T2, weight = FontWeight.Medium, maxLines = 1)
        }
        if (rating != null && rating > 0) {
            if (parts.isNotEmpty()) Txt("·", size = 13.sp, color = T3)
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                IconView(Icon.StarFilled, 13.dp, WARN)
                Txt(decimal("%.1f", rating), size = 13.sp, color = T2, weight = FontWeight.Medium, maxLines = 1)
            }
        }
    }
}

/**
 * Scrolling that moves only as far as needed to show the focused element, keeping `top`
 * free before it and `bottom` after it (left and right in a row). (Android TV's own keeps
 * it a third into the list, which scrolls the page titles away as soon as a page opens, and
 * makes a row of cards jump by several cards at once.) `header`: the list whose first item is
 * the header of the page, shown from its top when a control in it is focused.
 */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun MinimalScroll(top: Dp = 96.dp, bottom: Dp = 32.dp, header: LazyListState? = null, content: @Composable () -> Unit) {
    val density = LocalDensity.current
    val before = with(density) { top.toPx() }
    val after = with(density) { bottom.toPx() }
    val spec = remember(before, after, header) {
        object : BringIntoViewSpec {
            override fun calculateScrollDistance(offset: Float, size: Float, containerSize: Float): Float {
                val end = offset + size
                // (item 0 on screen: its offset is what the page hides of it)
                val first = header?.let { Snapshot.withoutReadObservation { it.layoutInfo.visibleItemsInfo.firstOrNull() } }
                if (first != null && first.index == 0 && end - first.offset <= first.size) {
                    return headerScroll(end - first.offset, -first.offset.toFloat(), containerSize, after)
                }
                return when {
                    offset < before -> offset - before
                    end > containerSize - after -> minOf(end - containerSize + after, offset - before)
                    else -> 0f
                }
            }
        }
    }
    CompositionLocalProvider(LocalBringIntoViewSpec provides spec, content = content)
}

/**
 * A backdrop with its gradients drawn into it, once when it loads: cut to the size it is
 * shown at (from the top), then darkened with the page colour `across` (left to right)
 * and `down` (top to bottom), as (position, opacity) stops. Drawing gradients over the
 * image instead filled the area two more times at each frame, which the graphics chip of
 * a TV box cannot afford while the page moves. Never larger than the image received (the
 * graphics chip enlarges it), and opaque: nothing to blend with what is under it.
 */
class Faded(name: String, private val across: List<Pair<Float, Float>>, private val down: List<Pair<Float, Float>>) : Transformation() {
    override val cacheKey = "faded-$name-2"

    override suspend fun transform(input: Bitmap, size: CoilSize): Bitmap {
        val shownW = size.width.pxOrElse { input.width }
        val shownH = size.height.pxOrElse { input.height }
        val enlarged = maxOf(shownW.toFloat() / input.width, shownH.toFloat() / input.height, 1f)
        val w = (shownW / enlarged).roundToInt().coerceAtLeast(1)
        val h = (shownH / enlarged).roundToInt().coerceAtLeast(1)
        val out = createBitmap(w, h)
        out.setHasAlpha(false)
        val canvas = AndroidCanvas(out)
        val scale = maxOf(w.toFloat() / input.width, h.toFloat() / input.height)
        canvas.translate((w - input.width * scale) / 2, 0f)
        canvas.scale(scale, scale)
        canvas.drawBitmap(input, 0f, 0f, AndroidPaint(AndroidPaint.FILTER_BITMAP_FLAG))
        canvas.setMatrix(null)
        val bg = BG.toArgb() and 0xFFFFFF
        fun shader(stops: List<Pair<Float, Float>>, x1: Float, y1: Float) = LinearGradient(
            0f, 0f, x1, y1,
            stops.map { (_, alpha) -> bg or ((alpha * 255).toInt() shl 24) }.toIntArray(),
            stops.map { it.first }.toFloatArray(),
            Shader.TileMode.CLAMP,
        )
        val paint = AndroidPaint()
        paint.shader = shader(across, w.toFloat(), 0f)
        canvas.drawRect(0f, 0f, w.toFloat(), h.toFloat(), paint)
        paint.shader = shader(down, 0f, h.toFloat())
        canvas.drawRect(0f, 0f, w.toFloat(), h.toFloat(), paint)
        return out
    }
}

/**
 * Fade of what an `AnimatedVisibility` shows, applied to each drawing directly. Its own
 * fadeIn/fadeOut draw the content into an intermediate surface first: over the whole screen
 * for the player's controls, a cost the graphics chip of a TV box feels, the video included.
 */
@Composable
fun AnimatedVisibilityScope.lightFade(): Modifier {
    val alpha by transition.animateFloat(label = "fade") { if (it == EnterExitState.Visible) 1f else 0f }
    return Modifier.graphicsLayer {
        this.alpha = alpha
        compositingStrategy = CompositingStrategy.ModulateAlpha
    }
}
