package app.lantern.tv

import androidx.compose.runtime.snapshots.Snapshot
import app.lantern.tv.jellyfin.BEFORE_DECADES
import app.lantern.tv.jellyfin.Chapter
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.JSON
import app.lantern.tv.jellyfin.Lang
import app.lantern.tv.jellyfin.MediaSource
import app.lantern.tv.jellyfin.MediaStream
import app.lantern.tv.jellyfin.TAG_GENRES
import app.lantern.tv.jellyfin.TechRow
import app.lantern.tv.jellyfin.UserData
import app.lantern.tv.jellyfin.decadeLabel
import app.lantern.tv.jellyfin.label
import app.lantern.tv.jellyfin.techRows
import app.lantern.tv.player.Sound
import app.lantern.tv.ui.ACCENT
import app.lantern.tv.ui.fmtSpeed
import app.lantern.tv.ui.leftText
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class I18nTest {
    /** (the other tests are written for the default language) */
    @After
    fun backToDefault() {
        App.prefs = Prefs()
    }

    private fun <T> inLang(lang: UiLang, block: () -> T): T {
        App.prefs = App.prefs.copy(uiLang = lang)
        return block()
    }

    /** The same text in French, then in English. */
    private fun both(block: () -> String): Pair<String, String> = inLang(UiLang.French, block) to inLang(UiLang.English, block)

    @Test
    fun `texts follow the language chosen`() {
        assertEquals("Réglages", tr("Réglages", "Settings"))
        assertEquals("Réglages" to "Settings", both { tr("Réglages", "Settings") })
        assertEquals("À jour (1.0.0)" to "Up to date (1.0.0)", both { UpdateCheck.UpToDate.message("1.0.0") })
        assertEquals("nuit" to "night", both { Sound(night = true).describe(custom = true) })
        assertEquals("Chapitre 1" to "Chapter 1", both { listOf(Chapter()).label(0) })
        assertEquals("Années 1990" to "1990s", both { decadeLabel(1990) })
        assertEquals("Avant 1980" to "Before 1980", both { decadeLabel(BEFORE_DECADES) })
    }

    @Test
    fun `the language is read from a Compose state`() {
        val read = mutableSetOf<Any>()
        Snapshot.takeSnapshot { read += it }.run {
            enter { tr("a", "b") }
            dispose()
        }
        assertTrue(read.isNotEmpty())
    }

    /** The states `block` reads. */
    private fun reads(block: () -> Unit): Set<Any> {
        val read = mutableSetOf<Any>()
        Snapshot.takeSnapshot { read += it }.run {
            enter(block)
            dispose()
        }
        return read
    }

    /** The states that change with the preferences becoming `prefs`. */
    private fun writes(prefs: Prefs): Set<Any> {
        val written = mutableSetOf<Any>()
        Snapshot.takeMutableSnapshot(writeObserver = { written += it }).run {
            enter { App.prefs = prefs }
            dispose()
        }
        return written
    }

    @Test
    fun `texts and accent only follow their own preference`() {
        val text = reads { tr("a", "b") }
        val accent = reads { ACCENT }
        val other = writes(Prefs(hideAfter = 12, autoSkip = true, lastLibraryId = "x"))
        assertTrue(other.isNotEmpty())
        assertTrue((other intersect (text + accent)).isEmpty())
        assertEquals(text, writes(Prefs(uiLang = UiLang.English)) intersect (text + accent))
        assertEquals(accent, writes(Prefs(accent = 0xE50914)) intersect (text + accent))
    }

    @Test
    fun `language and accent follow the preferences`() {
        App.prefs = Prefs(uiLang = UiLang.English, accent = 0xE50914)
        assertEquals(UiLang.English to 0xE50914, App.uiLang to App.accent)
        App.prefs = Prefs()
        assertEquals(Prefs().uiLang to Prefs().accent, App.uiLang to App.accent)
    }

    @Test
    fun `counts agree with their noun`() {
        assertEquals("0 titre" to "0 titles", both { titleCount(0) })
        assertEquals("1 titre" to "1 title", both { titleCount(1) })
        assertEquals("1\u202F234 titres" to "1,234 titles", both { titleCount(1234) })
        assertEquals("2 saisons" to "2 seasons", both { seasonCount(2) })
        assertEquals("1 épisode" to "1 episode", both { episodeCount(1) })
        assertEquals("3 non vus" to "3 unwatched", both { unwatchedCount(3) })
    }

    @Test
    fun `numbers are written as in the language`() {
        assertEquals("1,25×" to "1.25×", both { fmtSpeed(1.25) })
        assertEquals("7,8" to "7.8", both { decimal("%.1f", 7.81f) })
        val item = Item(runTimeTicks = 60 * 60 * 10_000_000L, userData = UserData(playbackPositionTicks = 30 * 60 * 10_000_000L, playedPercentage = 50.0))
        assertEquals("50 % · reste 30 min" to "50% · 30 min left", both { leftText(item).orEmpty() })
    }

    @Test
    fun `technical information in English`() {
        val source = MediaSource(
            size = 12_400_000_000,
            mediaStreams = listOf(MediaStream(kind = "Video", codec = "hevc", height = 360, realFrameRate = 23.976f), MediaStream(kind = "Subtitle", isForced = true)),
        )
        assertEquals(
            listOf(
                TechRow("Video", listOf("360p HEVC · 23.976 fps")),
                TechRow("Subtitles", listOf("Unknown (forced)")),
                TechRow("File", listOf("12.4 GB")),
            ),
            inLang(UiLang.English) { techRows(source) },
        )
    }

    @Test
    fun `languages and genres have a name`() {
        assertEquals("Coréen" to "Korean", both { langLabel(Lang.Korean) })
        assertEquals("École" to "School", both { genreLabel("École") })
        // (a genre of the server is shown as it is)
        assertEquals("Drame" to "Drame", both { genreLabel("Drame") })
        for (lang in UiLang.entries) inLang(lang) {
            assertEquals(Lang.entries.size, Lang.entries.map(::langLabel).distinct().size)
            assertEquals(TAG_GENRES.size, TAG_GENRES.keys.map(::genreLabel).distinct().size)
        }
        assertEquals(listOf("Français", "English"), UiLang.entries.map { it.label })
    }

    private fun read(json: String) = JSON.decodeFromString(Prefs.serializer(), json)

    @Test
    fun `preferences saved before the languages are still read`() {
        val old = read(
            """{"Audio":"Japanese","Subtitles":"Full","Resume":false,"AutoSkip":true,"AutoNext":false,"HideAfter":8,"Accent":123,
               "Speed":1.25,"StatsAtLaunch":true,"StartPage":"LastLibrary","LastLibraryId":"x"}""",
        )
        assertEquals(
            Prefs(Lang.Japanese, SubPref.Full, Lang.French, false, true, false, 8, 123, 1.25, true, StartPage.LastLibrary, "x", UiLang.French),
            old,
        )
        assertEquals(Prefs(), read("{}"))
    }

    @Test
    fun `preferences survive being saved`() {
        val prefs = Prefs(audio = Lang.Original, subtitles = SubPref.ForcedOnly, subLang = Lang.Korean, uiLang = UiLang.English)
        assertEquals(prefs, read(JSON.encodeToString(Prefs.serializer(), prefs)))
        // (a language of a later version, unknown to this one)
        assertEquals(prefs.copy(uiLang = UiLang.French), read(JSON.encodeToString(Prefs.serializer(), prefs).replace("\"English\"", "\"Klingon\"")))
    }
}
