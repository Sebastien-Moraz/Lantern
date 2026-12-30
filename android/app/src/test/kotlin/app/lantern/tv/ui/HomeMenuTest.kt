package app.lantern.tv.ui

import app.lantern.tv.HomeData
import app.lantern.tv.HomeRow
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.UserData
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The rows of the home page after an action of the menu of a card. */
class HomeMenuTest {
    private fun title(id: String, ticks: Long = 0) =
        Item(id, id, "Movie", userData = UserData(ticks, if (ticks > 0) 40.0 else null))

    private val b = title("b", 20)
    private val home = HomeData(
        emptyList(),
        listOf(
            HomeRow("resume", listOf(title("a", 10), b, title("c", 30)), true),
            HomeRow("nextup", listOf(title("n")), true),
            HomeRow("favorites", listOf(title("Alien"), title("Zodiac")), false),
            HomeRow("latest-films", listOf(b, title("n")), false, "Films"),
        ),
    )

    private fun HomeData.row(key: String) = rows.firstOrNull { it.key == key }?.items.orEmpty()
    private fun HomeData.ids(key: String) = row(key).map { it.id }

    @Test
    fun `a title taken out of the resume row is not watched`() {
        val after = home.withoutResume("b")
        assertEquals(listOf("a", "c"), after.ids("resume"))
        assertEquals(listOf("n"), after.ids("nextup"))
        val copy = after.row("latest-films").first()
        assertEquals(0.0, copy.resumeSecs, 0.0)
        assertNull(copy.progress)
        assertFalse(copy.played)
    }

    @Test
    fun `a title watched leaves the rows of what is to watch`() {
        val after = home.withPlayed("b", true).withPlayed("n", true)
        assertEquals(listOf("a", "c"), after.ids("resume"))
        // (left empty)
        assertTrue(after.rows.none { it.key == "nextup" })
        assertTrue(after.row("latest-films").all { it.played && it.progress == null })
        assertFalse(after.withPlayed("b", false).row("latest-films").first().played)
    }

    @Test
    fun `a refused mark is undone without touching the favorite`() {
        val undone = home.withPlayed("b", true).withFavorite(b, true).restored(home, b)
        assertEquals(listOf("a", "b", "c"), undone.ids("resume"))
        assertTrue(undone.row("latest-films").first().let { !it.played && it.favorite && it.progress != null })
        assertEquals(home, home.restored(home, b))
        // the row had gone with its only title
        val n = title("n")
        assertEquals(home, home.withPlayed("n", true).restored(home, n))
    }

    @Test
    fun `favorites come and go in their row`() {
        val added = home.withFavorite(b, true)
        assertEquals(listOf("Alien", "b", "Zodiac"), added.ids("favorites"))
        assertTrue(added.row("resume")[1].favorite)
        assertEquals(added, added.withFavorite(b, true))
        assertEquals(home, added.withFavorite(b, false))
        // the row appears with its first title, for films and series only
        val none = home.copy(rows = home.rows.filter { it.key != "favorites" })
        assertEquals(listOf("resume", "nextup", "favorites", "latest-films"), none.withFavorite(b, true).rows.map { it.key })
        assertEquals(none.rows.size, none.withFavorite(b.copy(kind = "Episode"), true).rows.size)
    }

    @Test
    fun `the focus goes back to the card or to the one beside it`() {
        fun after(row: String, id: String, now: HomeData) = cardAfter(home, now, row, id)
        assertEquals("resume|b", after("resume", "b", home))
        assertEquals("resume|c", after("resume", "b", home.withoutResume("b")))
        assertEquals("resume|b", after("resume", "c", home.withoutResume("c")))
        // its row is gone: the one in its place
        assertEquals("favorites|Alien", after("nextup", "n", home.withPlayed("n", true)))
        assertNull(after("resume", "b", home.copy(rows = emptyList())))
    }
}
