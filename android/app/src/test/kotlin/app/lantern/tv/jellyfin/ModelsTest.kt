package app.lantern.tv.jellyfin

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ModelsTest {
    @Test
    fun `reads an episode as Jellyfin writes it`() {
        val item = JSON.decodeFromString<Item>(
            """{"Id":"e1","Name":"Pilote","Type":"Episode","SeriesName":"Lost","ParentIndexNumber":1,"IndexNumber":3,
               "RunTimeTicks":24000000000,"UnknownField":{"a":1},"Overview":null,
               "UserData":{"PlaybackPositionTicks":6000000000,"PlayedPercentage":25.0,"Played":false}}""",
        )
        assertEquals("S01E03", item.episodeCode)
        assertEquals("Lost — S01E03 · Pilote", item.displayTitle)
        assertEquals(2400.0, item.runtimeSecs!!, 0.0)
        assertEquals(600.0, item.resumeSecs, 0.0)
        assertEquals(0.25f, item.progress!!, 0f)
        assertNull(item.overview)
        assertTrue(item.isPlayable)
    }

    @Test
    fun `the favorite mark is read, and changed without touching the rest`() {
        val item = JSON.decodeFromString<Item>("""{"Id":"f","UserData":{"Played":true,"IsFavorite":true}}""")
        assertTrue(item.favorite)
        val removed = item.withFavorite(false)
        assertFalse(removed.favorite)
        assertTrue(removed.played)
        // an item that came without user data
        assertFalse(Item().favorite)
        assertTrue(Item().withFavorite(true).favorite)
    }

    @Test
    fun `the cast has actors first, then directors, each person once`() {
        val item = Item(
            people = listOf(
                Person("d", "Director", kind = "Director"),
                Person("a", "Actor", role = "Hero", kind = "Actor"),
                Person("w", "Writer", kind = "Writer"),
                Person("a", "Actor", role = "Twin", kind = "Actor"),
                Person("g", "Guest", kind = "GuestStar"),
                Person("a", "Actor", kind = "Director"),
            ),
        )
        assertEquals(listOf("a", "g", "d"), item.cast.map { it.id })
        assertEquals("Hero", item.cast.first().role)
    }

    @Test
    fun `the French trailer is preferred when French is wanted`() {
        val item = Item(
            remoteTrailers = listOf(
                Trailer("https://y/1", "13 HOURS - Bande Annonce VOST"),
                Trailer("https://y/2", "13 HOURS - Bande Annonce VF"),
            ),
        )
        assertEquals("https://y/2", item.trailerUrl(french = true))
        assertEquals("https://y/1", item.trailerUrl(french = false))
        assertEquals("https://y/1", item.copy(remoteTrailers = item.remoteTrailers.take(1)).trailerUrl(french = true))
    }

    @Test
    fun `only web links are trailers`() {
        assertNull(Item().trailerUrl(french = true))
        assertNull(Item(remoteTrailers = listOf(Trailer("file:///etc/passwd"), Trailer("intent://x"))).trailerUrl(french = false))
    }

    private val chapters = JSON.decodeFromString<Item>(
        """{"Id":"f","Chapters":[
           {"StartPositionTicks":0,"Name":"Prologue","ImageDateModified":"0001-01-01T00:00:00Z"},
           {"StartPositionTicks":1000000000,"Name":" "},
           {"StartPositionTicks":2005000000}]}""",
    ).chapters

    @Test
    fun `reads chapters`() {
        assertEquals(listOf(0.0, 100.0, 200.5), chapters.map { it.startSecs })
        assertEquals(listOf("Prologue", "Chapitre 2", "Chapitre 3"), chapters.indices.map { chapters.label(it) })
        assertTrue(JSON.decodeFromString<Item>("""{"Id":"f"}""").chapters.isEmpty())
    }

    @Test
    fun `finds the chapters around a position`() {
        fun around(pos: Double) = Triple(chapters.previousBefore(pos), chapters.currentAt(pos), chapters.nextAfter(pos))
        assertEquals(Triple(0, 0, 1), around(0.0))
        assertEquals(Triple(0, 0, 1), around(50.0))
        // just reached (or the frame before): the previous one, then back to its start
        assertEquals(Triple(0, 1, 2), around(99.96))
        assertEquals(Triple(0, 1, 2), around(102.0))
        assertEquals(Triple(1, 1, 2), around(110.0))
        assertEquals(Triple(2, 2, null), around(500.0))
        // nothing before a first chapter that starts late, nothing without chapters
        assertNull(chapters.drop(1).previousBefore(20.0))
        assertEquals(0, chapters.drop(1).nextAfter(20.0))
        assertNull(emptyList<Chapter>().currentAt(5.0))
        assertNull(emptyList<Chapter>().nextAfter(5.0))
        assertNull(emptyList<Chapter>().previousBefore(5.0))
    }

    @Test
    fun `transcoding only below the original`() {
        val source = MediaSource(bitrate = 12_000_000, mediaStreams = listOf(MediaStream(kind = "Video", width = 1920, height = 800)))
        assertEquals("1080p", source.resolutionLabel)
        assertFalse(Quality(1920, 1080, 20_000_000).needsTranscode(source))
        assertTrue(Quality(1920, 1080, 8_000_000).needsTranscode(source))
        assertTrue(Quality(1280, 720, 20_000_000).needsTranscode(source))
    }

    @Test
    fun `previews in the smallest width that is large enough`() {
        fun info(w: Int) = TrickplayInfo(width = w, tileWidth = 10, tileHeight = 10, thumbnailCount = 5, interval = 10_000)
        val item = Item(trickplay = mapOf("s" to mapOf("160" to info(160), "480" to info(480), "320" to info(320))))
        assertEquals(320, item.trickplayFor("s")!!.width)
        assertNull(item.trickplayFor("other"))
    }

    @Test
    fun `technical information of a file`() {
        val source = JSON.decodeFromString<MediaSource>(
            """{"Path":"/films/a.mkv","Size":12400000000,"MediaStreams":[
               {"Type":"Video","Codec":"hevc","Profile":"Main 10","Width":3840,"Height":1600,
                "VideoRangeType":"DOVIWithHDR10","RealFrameRate":23.976,"BitRate":24600000},
               {"Type":"Audio","DisplayTitle":"Français - E-AC3 5.1"},
               {"Type":"Audio","Language":"eng"},
               {"Type":"Subtitle","DisplayTitle":"Français","IsForced":true},
               {"Type":"Subtitle"}]}""",
        )
        assertEquals(
            listOf(
                TechRow("Vidéo", listOf("4K HEVC (Main 10) · Dolby Vision · 23,976 i/s · 25 Mbit/s")),
                TechRow("Audio", listOf("Français - E-AC3 5.1", "eng")),
                TechRow("Sous-titres", listOf("Français (forcés) · Inconnue")),
                TechRow("Fichier", listOf("/films/a.mkv · 12,4 Go")),
            ),
            techRows(source),
        )
    }

    @Test
    fun `technical information with little known`() {
        val source = MediaSource(
            container = "mp4",
            mediaStreams = listOf(MediaStream(kind = "Video", codec = "h264", width = 640, height = 360, videoRangeType = "SDR", realFrameRate = 25f)),
        )
        assertEquals(
            listOf(TechRow("Vidéo", listOf("360p H264 · 25 i/s")), TechRow("Fichier", listOf("mp4"))),
            techRows(source),
        )
        assertTrue(techRows(MediaSource()).isEmpty())
    }

    private fun version(id: String, name: String?, width: Int, size: Long) =
        MediaSource(id = id, name = name, size = size, mediaStreams = listOf(MediaStream(kind = "Video", codec = "hevc", width = width)))

    @Test
    fun `the name of a version is read from the server`() {
        assertEquals("Director's Cut", JSON.decodeFromString<MediaSource>("""{"Id":"a","Name":"Director's Cut"}""").name)
        assertNull(JSON.decodeFromString<MediaSource>("""{"Id":"a","Name":null}""").name)
    }

    @Test
    fun `versions are labelled by name, or by file`() {
        val sources = listOf(
            version("a", "Director's Cut", 3840, 55_300_000_000),
            version("b", null, 1920, 8_000_000_000),
            version("c", "  ", 1280, 0),
            MediaSource(),
        )
        assertEquals(listOf("Director's Cut", "1080p HEVC · 8,0 Go", "720p HEVC", "Version"), versionLabels(sources))
    }

    @Test
    fun `versions with the same name are told apart`() {
        assertEquals(
            listOf("Film · 4K HEVC · 50,0 Go", "Film · 1080p HEVC · 8,0 Go"),
            versionLabels(listOf(version("a", "Film", 3840, 50_000_000_000), version("b", "Film", 1920, 8_000_000_000))),
        )
        assertEquals(
            listOf("Film · 1080p HEVC (1)", "Film · 1080p HEVC (2)", "VO"),
            versionLabels(listOf(version("a", "Film", 1920, 0), version("b", "Film", 1920, 0), version("c", "VO", 1920, 0))),
        )
        assertEquals(listOf("Version (1)", "Version (2)"), versionLabels(listOf(MediaSource(), MediaSource())))
    }

    @Test
    fun `a version is found by id, otherwise the first one`() {
        val item = Item(mediaSources = listOf(version("a", null, 3840, 1), version("b", null, 1920, 1)))
        assertEquals("b", item.source("b")?.id)
        assertEquals("a", item.source(null)?.id)
        assertEquals("a", item.source("gone")?.id)
        assertNull(Item().source("a"))
    }

    @Test
    fun `server addresses`() {
        assertEquals("http://192.168.1.10:8096", normalizeServer(" 192.168.1.10:8096/ "))
        assertEquals("https://jelly.example", normalizeServer("https://jelly.example"))
    }

    @Test
    fun `genres are added then removed`() {
        val both = LibraryQuery().toggleGenre("Drame").toggleGenre("Action")
        assertEquals(setOf("Drame", "Action"), both.genres)
        assertEquals(setOf("Action"), both.toggleGenre("Drame").genres)
    }

    @Test
    fun `random order is asked for in one go`() {
        assertEquals(120, LibraryQuery(Sort.Rating).pageSize(120))
        assertEquals(10_000, LibraryQuery(Sort.Random).pageSize(120))
        assertEquals(10_000, LibraryQuery(onlyHdr = true).pageSize(120))
    }

    @Test
    fun `active filters are counted then cleared`() {
        val sorted = LibraryQuery(Sort.Year, reversed = true)
        assertEquals(0, sorted.activeFilterCount)
        val query = sorted.copy(
            unplayed = true, favorites = true, only4k = true, onlyHdr = true,
            minRating = 7, decade = 2010, year = 2014, genres = setOf("Drame", "Action"),
        )
        assertEquals(8, query.activeFilterCount)
        assertEquals(sorted, query.withoutFilters())
    }

    @Test
    fun `a decade stands for its years`() {
        assertTrue(LibraryQuery().years.isEmpty())
        val query = LibraryQuery().withDecade(2020)
        assertEquals((2020..2029).toList(), query.years)
        assertEquals(listOf(2023), query.copy(year = 2023).years)
        val old = query.copy(year = 2023).withDecade(BEFORE_DECADES).years
        assertTrue(1895 in old && 1979 in old && 1980 !in old)
    }

    @Test
    fun `only decades with titles are offered`() {
        val filters = JSON.decodeFromString<QueryFilters>("""{"Genres":["Drame"],"Years":[1927,1979,1980,1999,2010,2014,2023]}""")
        assertEquals(listOf("Drame"), filters.genres)
        assertEquals(listOf(2020, 2010, 1990, 1980, BEFORE_DECADES), filters.decades)
        assertEquals(listOf(2014, 2010), filters.yearsOf(2010))
        assertEquals(listOf(1979, 1927), filters.yearsOf(BEFORE_DECADES))
        assertEquals(listOf("Années 1990", "Avant 1980"), listOf(decadeLabel(1990), decadeLabel(BEFORE_DECADES)))
        assertTrue(QueryFilters().decades.isEmpty())
    }

    @Test
    fun `HDR is read from the video of any version`() {
        fun hdr(vararg ranges: String?) = Item(
            mediaSources = ranges.map {
                MediaSource(mediaStreams = listOf(MediaStream(kind = "Audio", videoRangeType = "HDR10"), MediaStream(kind = "Video", videoRangeType = it)))
            },
        ).isHdr
        for (range in listOf("HDR10", "HDR10Plus", "HLG", "DOVI", "DOVIWithSDR")) assertTrue(range, hdr(range))
        assertTrue(hdr("SDR", "HDR10"))
        for (range in listOf(null, "", "SDR", "Unknown")) assertFalse("$range", hdr(range))
        assertFalse(hdr())
    }
}
