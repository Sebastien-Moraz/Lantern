package app.lantern.tv

import app.lantern.tv.jellyfin.Item
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class WatchNextTest {
    private fun episode(id: String, series: String) = Item(id = id, kind = "Episode", seriesId = series)
    private fun movie(id: String) = Item(id = id, kind = "Movie")

    @Test
    fun `a series appears once, its episode in progress first`() {
        val entries = watchNextEntries(
            resume = listOf(episode("a2", "a"), movie("m")),
            nextUp = listOf(episode("a3", "a"), episode("b1", "b")),
        )
        assertEquals(listOf("a2" to true, "m" to true, "b1" to false), entries.map { it.item.id to it.started })
    }

    @Test
    fun `the row stays short and holds only what plays`() {
        val entries = watchNextEntries(List(15) { movie("m$it") } + Item(id = "s", kind = "Series"), emptyList())
        assertEquals(10, entries.size)
        assertEquals(emptyList<WatchNextEntry>(), watchNextEntries(listOf(Item(id = "s", kind = "Series")), emptyList()))
    }

    @Test
    fun `only links of the row are followed`() {
        val id = "7791986f159b491a8c4e104255746816"
        assertEquals(id, playLinkId("lantern://play/$id"))
        assertNull(playLinkId(null))
        assertNull(playLinkId(id))
        assertNull(playLinkId("lantern://play/../../Users"))
        assertNull(playLinkId("https://play/$id"))
    }
}
