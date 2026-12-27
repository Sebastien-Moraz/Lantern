package app.lantern.tv.jellyfin

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Same cases as the desktop app (`src/jellyfin/tracks.rs`): both must choose alike. */
class TracksTest {
    private fun track(kind: String, index: Int, lang: String?, title: String? = null, default: Boolean = false) =
        MediaStream(kind = kind, index = index, language = lang, title = title, isDefault = default)

    private fun pick(vararg streams: MediaStream, carry: Carry? = null) =
        Tracks.pick(MediaSource(mediaStreams = streams.toList()), carry).let { (a, s) -> a?.index to s?.index }

    @Test
    fun `French audio found by its title, though not the default`() {
        assertEquals(2, pick(track("Audio", 1, "jpn", default = true), track("Audio", 2, null, "French")).first)
    }

    @Test
    fun `audio description and Quebec French avoided`() {
        val audio = pick(track("Audio", 1, "fra", "Descriptive"), track("Audio", 2, "fra", "VFQ"), track("Audio", 3, "fra", "VFF")).first
        assertEquals(3, audio)
    }

    @Test
    fun `French audio gets forced subtitles only`() {
        val audio = track("Audio", 1, "fra")
        assertEquals(3, pick(audio, track("Subtitle", 2, "fra", "FR Full [ASS]"), track("Subtitle", 3, "fra", "Forced")).second)
        assertNull(pick(audio, track("Subtitle", 2, "fra")).second)
    }

    @Test
    fun `Japanese audio gets full French subtitles`() {
        val subtitle = pick(
            track("Audio", 1, "jpn"),
            track("Subtitle", 2, "fra", "Forced"),
            track("Subtitle", 3, "fra", "SDH"),
            track("Subtitle", 4, "fra", "Full"),
        ).second
        assertEquals(4, subtitle)
    }

    @Test
    fun `a choice made by hand is carried over`() {
        val streams = arrayOf(track("Audio", 1, "fra"), track("Audio", 2, "jpn"), track("Subtitle", 3, "fra", "Full"))
        assertEquals(2 to 3, pick(*streams, carry = Carry(audio = Lang.Japanese)))
        assertEquals(2 to null, pick(*streams, carry = Carry(audio = Lang.Japanese, sub = SubWish.Off)))
    }
}
