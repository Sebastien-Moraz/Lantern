// The playback as the system sees it: the sound (audio focus: another app that takes it pauses
// the video) and the media session (what the Assistant, a phone or a headset's keys drive). The
// keys of the remote reach the player directly while it is on screen (see `Player`).
package app.lantern.tv.player

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import app.lantern.tv.jellyfin.RemoteCommand
import kotlin.math.abs

/** A gap larger than this between the position and the one the system counts on is a seek, in seconds. */
private const val JUMP = 2.5

/** What the system is told of the playback. */
internal data class MediaNow(
    val title: String,
    val subtitle: String?,
    /** Seconds. */
    val duration: Double,
    val pos: Double,
    val speed: Double,
    val paused: Boolean,
    /** Opening, or waiting for the network. */
    val waiting: Boolean,
    val hasNext: Boolean,
) {
    val playing: Boolean get() = !paused && !waiting

    /**
     * The system moves the position on by itself: `true` when that no longer gives this one,
     * `elapsed` seconds after `last` was told to it.
     */
    fun differsFrom(last: MediaNow, elapsed: Double): Boolean =
        copy(pos = 0.0) != last.copy(pos = 0.0) ||
            abs(pos - (last.pos + if (last.playing) elapsed * last.speed else 0.0)) > JUMP
}

/** `onCommand`: what the system asks, in the words of the other remote controls. Main thread only. */
internal class SystemMedia(context: Context, private val onCommand: (RemoteCommand) -> Unit) {
    private val main = Handler(Looper.getMainLooper())
    private val audio = context.getSystemService(AudioManager::class.java)

    /** The playback as it is, and as the system was last told. */
    private var latest: MediaNow? = null
    private var told: MediaNow? = null
    private var toldAt = 0L

    // ------------------------------------------------------------ sound

    /** The sound is ours. */
    private var focused = false

    /** Paused by an interruption (the Assistant speaking…): goes on by itself afterwards. */
    private var interrupted = false

    private val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
        .setAudioAttributes(
            AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                .build(),
        )
        // (a short notification sound only lowers the volume: the system does it alone)
        .setOnAudioFocusChangeListener({ onFocus(it) }, main)
        .build()

    private fun onFocus(change: Int) {
        val paused = latest?.paused != false
        when (change) {
            AudioManager.AUDIOFOCUS_GAIN -> {
                focused = true
                if (interrupted) onCommand(RemoteCommand.Unpause)
                interrupted = false
            }
            AudioManager.AUDIOFOCUS_LOSS -> {
                focused = false
                interrupted = false
                if (!paused) onCommand(RemoteCommand.Pause)
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                focused = false
                if (!paused) {
                    interrupted = true
                    onCommand(RemoteCommand.Pause)
                }
            }
        }
    }

    // ------------------------------------------------------------ media session

    // (a player without a session plays all the same)
    private val session = runCatching { MediaSession(context, "Lantern") }.getOrNull()?.apply {
        setCallback(object : MediaSession.Callback() {
            override fun onPlay() = onCommand(RemoteCommand.Unpause)
            override fun onPause() = onCommand(RemoteCommand.Pause)
            override fun onStop() = onCommand(RemoteCommand.Stop)
            override fun onSkipToNext() = onCommand(RemoteCommand.NextTrack)
            override fun onSeekTo(pos: Long) = onCommand(RemoteCommand.Seek(pos / 1000.0))
            override fun onFastForward() = skip(30.0)
            override fun onRewind() = skip(-30.0)
        }, main)
        isActive = true
    }

    private fun skip(secs: Double) {
        latest?.let { onCommand(RemoteCommand.Seek((it.pos + secs).coerceAtLeast(0.0))) }
    }

    /** Called with each change of the playback, its position included. */
    fun update(now: MediaNow) {
        // (once each time it starts: a system that refuses is not asked again every second)
        if (now.playing && latest?.playing != true) {
            interrupted = false
            if (!focused) focused = audio.requestAudioFocus(request) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        }
        latest = now
        val last = told
        val clock = SystemClock.elapsedRealtime()
        if (last != null && !now.differsFrom(last, (clock - toldAt) / 1000.0)) return
        told = now
        toldAt = clock
        val session = session ?: return
        if (last == null || last.title != now.title || last.subtitle != now.subtitle || last.duration != now.duration) {
            session.setMetadata(
                MediaMetadata.Builder()
                    .putString(MediaMetadata.METADATA_KEY_TITLE, now.title)
                    .putString(MediaMetadata.METADATA_KEY_DISPLAY_TITLE, now.title)
                    .putString(MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE, now.subtitle)
                    .putLong(MediaMetadata.METADATA_KEY_DURATION, if (now.duration > 0) (now.duration * 1000).toLong() else -1)
                    .build(),
            )
        }
        val state = when {
            now.paused -> PlaybackState.STATE_PAUSED
            now.waiting -> PlaybackState.STATE_BUFFERING
            else -> PlaybackState.STATE_PLAYING
        }
        session.setPlaybackState(
            PlaybackState.Builder()
                .setActions(ACTIONS or if (now.hasNext) PlaybackState.ACTION_SKIP_TO_NEXT else 0)
                .setState(state, (now.pos * 1000).toLong(), if (now.playing) now.speed.toFloat() else 0f, clock)
                .build(),
        )
    }

    fun release() {
        audio.abandonAudioFocusRequest(request)
        session?.isActive = false
        session?.release()
    }

    private companion object {
        const val ACTIONS = PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or
            PlaybackState.ACTION_STOP or PlaybackState.ACTION_SEEK_TO or
            PlaybackState.ACTION_FAST_FORWARD or PlaybackState.ACTION_REWIND
    }
}
