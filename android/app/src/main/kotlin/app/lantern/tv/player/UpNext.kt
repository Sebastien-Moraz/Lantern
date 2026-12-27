// "Épisode suivant" card at the end of an episode: when it shows and its countdown
// (same rules as `src/player/up_next.rs` on the desktop).
package app.lantern.tv.player

import app.lantern.tv.jellyfin.MediaSegment
import kotlin.math.ceil

/** Seconds counted down before the next episode starts. */
const val COUNTDOWN = 10.0
/** Without credits running to the end of the file, the card shows this long before it. */
private const val LAST_SECONDS = 15.0

/**
 * Position from which the card shows: the start of the credits running to the end of the
 * file, otherwise the last seconds. Credits followed by a scene do not count: the next
 * episode would cut it off ("Passer le générique" leads to it).
 */
fun triggerStart(duration: Double, segments: List<MediaSegment>): Double? {
    if (duration <= 0) return null
    val credits = segments.firstOrNull { it.kind == "Outro" && it.start < duration && it.end >= duration - 3 }
    return credits?.start ?: (duration - LAST_SECONDS).coerceAtLeast(0.0)
}

/** The next episode is made ready this long before the end of the file, at the latest. */
private const val PREPARE_SECONDS = 60.0

/** Position from which the next episode is made ready: the last minute, or the credits if they start before. */
fun prepareStart(duration: Double, segments: List<MediaSegment>): Double? =
    triggerStart(duration, segments)?.let { minOf(it, duration - PREPARE_SECONDS).coerceAtLeast(0.0) }

/** State of the card for the episode being played (a new one for each playback). */
data class UpNext(
    val visible: Boolean = false,
    val elapsed: Double = 0.0,
    /** "Annuler": nothing starts by itself for this episode. */
    val cancelled: Boolean = false,
    /** The next episode has been asked for. */
    val started: Boolean = false,
) {
    /** The countdown has run out: the next episode must start (see [start]). */
    val due get() = visible && elapsed >= COUNTDOWN

    /** Whole seconds left, as displayed (10 → 0). */
    val secondsLeft get() = ceil(COUNTDOWN - elapsed).coerceAtLeast(0.0).toInt()

    /** Part of the countdown gone by (0..1). */
    val fraction get() = (elapsed / COUNTDOWN).coerceIn(0.0, 1.0).toFloat()

    /** The file has ended: may the next episode follow? */
    val followsEnd get() = !cancelled && !started

    /**
     * `trigger`: see [triggerStart], `null` when nothing may follow (no next episode,
     * preference off). `running`: the video is playing, the countdown advances by `dt`.
     */
    fun tick(pos: Double, trigger: Double?, dt: Double, running: Boolean): UpNext {
        val shown = !cancelled && !started && trigger != null && pos >= trigger
        // (seeking back: the countdown starts over; and it starts whole: `dt` was before the card)
        return copy(visible = shown, elapsed = if (!shown || !visible) 0.0 else if (running) elapsed + dt else elapsed)
    }

    fun cancel() = copy(visible = false, cancelled = true)

    /** The next episode is asked for (card, button or remote control). */
    fun start() = copy(visible = false, started = true)
}
