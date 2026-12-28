// Moving the focus with the remote: where it lands when it goes up or down into a row, and the
// sound of the moves the app makes itself.
package app.lantern.tv.ui

import android.os.Build
import android.view.SoundEffectConstants
import android.view.View
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.focusProperties
import app.lantern.tv.Screen

/** Gives the focus to the control `key` of the screen (see `screenFocus`); `false` if it is not laid out. */
internal fun Screen.focusOn(key: String): Boolean =
    controls[key]?.let { runCatching { it.requestFocus() }.getOrDefault(false) } ?: false

/**
 * Up and down enter this group on the first of `keys` that can take the focus: the system
 * would pick the control nearest to the one left, often in the middle of the row. To be
 * followed by a `focusGroup()`, unless it is on a lazy list.
 */
internal fun Modifier.entersOn(screen: Screen, keys: () -> List<String>): Modifier = focusProperties {
    onEnter = {
        if (requestedFocusDirection == FocusDirection.Up || requestedFocusDirection == FocusDirection.Down) {
            keys().any(screen::focusOn)
        }
    }
}

/**
 * Coming back from the navigation, on the left, gives the focus back to the control that had
 * it. (Not when a control asks for the focus itself: the direction is then `Enter`.)
 */
internal fun Modifier.returnsFromNav(screen: Screen): Modifier = focusProperties {
    onEnter = {
        if (requestedFocusDirection == FocusDirection.Right) screen.focusKey?.let(screen::focusOn)
    }
}

/** A card laid out in a row: its key, where it starts and its width. */
internal class LaidOut(val key: String, val start: Int, val size: Int)

/**
 * Cards to give the focus to when it enters a row, the best one first: the last one focused
 * (`last`) if it is still there, otherwise the first one shown whole. `end`: where the row stops.
 */
internal fun rowEntry(last: String?, cards: List<LaidOut>, end: Int): List<String> {
    val (whole, cut) = cards.partition { it.start >= 0 && it.start + it.size <= end }
    return (whole + cut).map { it.key }.sortedByDescending { it == last }
}

/** `rowEntry` of the row `row`, whose cards have the keys "row|key of the item" (see `screenFocus`). */
internal fun Screen.entryOf(row: String, state: LazyListState): List<String> {
    val shown = state.layoutInfo
    return rowEntry(lastInRow[row], shown.visibleItemsInfo.map { LaidOut("$row|${it.key}", it.offset, it.size) }, shown.viewportEndOffset)
}

/** Poster above or below the poster `focused` of a grid, in the same column; `null`: the focus leaves the grid. */
internal fun posterBeside(focused: Int, count: Int, columns: Int, down: Boolean): Int? = when {
    !down -> (focused - columns).takeIf { it >= 0 }
    focused + columns < count -> focused + columns
    // last row shorter: its last poster
    focused / columns < (count - 1) / columns -> count - 1
    else -> null
}

/**
 * How far to scroll a page for a control of its header: back to the very top, or as near to it
 * as leaves the control on screen, `after` above the bottom. `end`: where the control ends in
 * the header; `scrolled`: what the page hides of the header.
 */
internal fun headerScroll(end: Float, scrolled: Float, height: Float, after: Float): Float =
    (end + after - height).coerceAtLeast(0f) - scrolled

/**
 * The system's navigation sound, for a move the app makes itself in answer to a key: Compose
 * only plays it for its own moves.
 */
internal fun View.playMoveSound(direction: FocusDirection, repeated: Boolean = false) {
    val towards = when (direction) {
        FocusDirection.Up -> View.FOCUS_UP
        FocusDirection.Down -> View.FOCUS_DOWN
        FocusDirection.Left -> View.FOCUS_LEFT
        FocusDirection.Right -> View.FOCUS_RIGHT
        else -> return
    }
    playSoundEffect(
        if (Build.VERSION.SDK_INT >= 31) SoundEffectConstants.getConstantForFocusDirection(towards, repeated)
        else SoundEffectConstants.getContantForFocusDirection(towards),
    )
}
