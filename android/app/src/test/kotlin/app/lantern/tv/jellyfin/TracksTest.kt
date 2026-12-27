package app.lantern.tv.jellyfin

import app.lantern.tv.SubPref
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

    private fun pickWith(audio: Lang, subs: SubPref, subLang: Lang, vararg streams: MediaStream, carry: Carry? = null) =
        Tracks.pick(MediaSource(mediaStreams = streams.toList()), carry, audio, subs, subLang).let { (a, s) -> a?.index to s?.index }

    @Test
    fun `languages recognized by their codes`() {
        val codes = mapOf(
            Lang.French to "fr fre fra fr-CA", Lang.English to "en eng en-US", Lang.Japanese to "ja jpn", Lang.Spanish to "es spa es-419",
            Lang.German to "de ger deu", Lang.Italian to "it ita", Lang.Portuguese to "pt por pt-BR", Lang.Korean to "ko kor", Lang.Other to "sv swe",
        )
        for ((lang, list) in codes) for (code in list.split(' ')) assertEquals(code, lang, Tracks.lang(track("Audio", 1, code)))
        assertNull(Tracks.lang(track("Audio", 1, "und")))
    }

    @Test
    fun `languages recognized by the title`() {
        val titles = mapOf(
            "Castellano 5.1" to Lang.Spanish, "Español por defecto" to Lang.Spanish, "ES Full" to Lang.Spanish,
            "Allemand" to Lang.German, "DE Forced" to Lang.German, "Italiano" to Lang.Italian, "Português (Brasil)" to Lang.Portuguese,
            "한국어" to Lang.Korean, "Coréen" to Lang.Korean, "Japonais" to Lang.Japanese,
            // everyday words that are also codes
            "Version de France VFF" to Lang.French, "Piste de commentaires" to null, "Making it" to null,
        )
        for ((title, lang) in titles) assertEquals(title, lang, Tracks.lang(track("Audio", 1, null, title)))
        // the title set in the file, then the one made by the server
        assertEquals(Lang.German, Tracks.lang(MediaStream(kind = "Audio", title = "Surround", displayTitle = "DE - AC3")))
    }

    @Test
    fun `audio and full subtitles in each language`() {
        val codes = listOf(
            Lang.French to "fra", Lang.English to "eng", Lang.Japanese to "jpn", Lang.Spanish to "spa",
            Lang.German to "ger", Lang.Italian to "ita", Lang.Portuguese to "por", Lang.Korean to "kor",
        )
        val streams = codes.flatMapIndexed { i, (_, code) -> listOf(track("Audio", i, code), track("Subtitle", 100 + i, code), track("Subtitle", 200 + i, code, "Forced")) }
            .toTypedArray()
        codes.forEachIndexed { i, (lang, _) ->
            assertEquals(i to 100 + i, pickWith(lang, SubPref.Full, lang, *streams))
            // already understood: the translated passages only
            assertEquals(i to 200 + i, pickWith(lang, SubPref.Auto, lang, *streams))
            assertEquals(i to null, pickWith(lang, SubPref.Off, lang, *streams))
        }
        assertEquals(4 to 103, pickWith(Lang.German, SubPref.Auto, Lang.Spanish, *streams))
        assertEquals(4 to 203, pickWith(Lang.German, SubPref.ForcedOnly, Lang.Spanish, *streams))
    }

    @Test
    fun `missing subtitle language`() {
        val streams = arrayOf(track("Audio", 1, "jpn"), track("Subtitle", 2, "eng"), track("Subtitle", 3, "fra"))
        assertEquals(1 to 2, pickWith(Lang.Japanese, SubPref.Auto, Lang.Korean, *streams))
        assertEquals(1 to null, pickWith(Lang.Japanese, SubPref.Full, Lang.Korean, *streams))
        assertEquals(1 to 3, pickWith(Lang.Japanese, SubPref.Auto, Lang.English, streams[0], streams[2]))
    }

    @Test
    fun `the original audio is the default track, otherwise the first, never an audio description`() {
        val described = track("Audio", 1, "eng", "Audiodescription", default = true)
        val french = track("Audio", 2, "fra")
        val korean = track("Audio", 3, "kor", default = true)
        assertEquals(3, pickWith(Lang.Original, SubPref.Auto, Lang.French, described, french, korean).first)
        assertEquals(2, pickWith(Lang.Original, SubPref.Auto, Lang.French, described, french).first)
        // (nothing else: better than no sound)
        assertEquals(1, pickWith(Lang.Original, SubPref.Auto, Lang.French, described).first)
        // a choice made by hand comes first
        assertEquals(2, pickWith(Lang.Original, SubPref.Auto, Lang.French, french, korean, carry = Carry(audio = Lang.French)).first)
    }

    @Test
    fun `subtitles in the original language`() {
        val swedish = track("Audio", 1, "swe", default = true)
        val french = track("Audio", 2, "fra")
        val subs = arrayOf(track("Subtitle", 3, "dan"), track("Subtitle", 4, "sv"), track("Subtitle", 5, "sv", "Forced"), track("Subtitle", 6, "fra"))
        assertEquals(2 to 4, pickWith(Lang.French, SubPref.Auto, Lang.Original, swedish, french, *subs))
        assertEquals(1 to 5, pickWith(Lang.Original, SubPref.Auto, Lang.Original, swedish, french, *subs))
        assertEquals(1 to 4, pickWith(Lang.Original, SubPref.Full, Lang.Original, swedish, french, *subs))
    }

    @Test
    fun `subtitles follow the audio track chosen by hand`() {
        val german = track("Audio", 1, "deu")
        val source = MediaSource(mediaStreams = listOf(german, track("Audio", 2, "spa"), track("Subtitle", 3, "spa"), track("Subtitle", 4, "spa", "Forzados")))
        fun follow(a: MediaStream) = Tracks.subtitle(source, a, null, Lang.Spanish, SubPref.Auto, Lang.Spanish)?.index
        assertEquals(listOf(3, 4), source.mediaStreams.take(2).map(::follow))
    }
}
