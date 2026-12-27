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

    @Test
    fun `server addresses`() {
        assertEquals("http://192.168.1.10:8096", normalizeServer(" 192.168.1.10:8096/ "))
        assertEquals("https://jelly.example", normalizeServer("https://jelly.example"))
    }
}
