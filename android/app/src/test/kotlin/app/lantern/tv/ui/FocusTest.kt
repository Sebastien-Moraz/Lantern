package app.lantern.tv.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FocusTest {
    /** Cards of 100, 10 apart, the first one starting at `from`. */
    private fun cards(from: Int, vararg keys: String) = keys.mapIndexed { i, key -> LaidOut(key, from + i * 110, 100) }

    @Test
    fun `a row is entered on its first card`() {
        assertEquals("a", rowEntry(null, cards(0, "a", "b", "c"), 400).first())
    }

    @Test
    fun `a row is entered on the card left last`() {
        assertEquals("b", rowEntry("b", cards(0, "a", "b", "c"), 400).first())
        // (gone, or scrolled away)
        assertEquals("a", rowEntry("z", cards(0, "a", "b", "c"), 400).first())
    }

    @Test
    fun `a card cut by the edge of the row comes after the whole ones`() {
        assertEquals(listOf("b", "c", "a", "d"), rowEntry(null, cards(-50, "a", "b", "c", "d"), 300))
        assertEquals(listOf("a"), rowEntry(null, cards(-50, "a"), 40))
        assertEquals(emptyList<String>(), rowEntry(null, emptyList(), 300))
    }

    @Test
    fun `up and down keep the column of the posters`() {
        assertEquals(8, posterBeside(2, count = 20, columns = 6, down = true))
        assertEquals(2, posterBeside(8, count = 20, columns = 6, down = false))
        // last row shorter: its last poster
        assertEquals(19, posterBeside(16, count = 20, columns = 6, down = true))
        // out of the grid
        assertNull(posterBeside(19, count = 20, columns = 6, down = true))
        assertNull(posterBeside(5, count = 20, columns = 6, down = false))
    }

    @Test
    fun `a control of the header brings back the top of the page`() {
        assertEquals(-160f, headerScroll(end = 340f, scrolled = 160f, height = 540f, after = 32f))
        assertEquals(0f, headerScroll(end = 340f, scrolled = 0f, height = 540f, after = 32f))
    }

    @Test
    fun `a control too low in the header stays on screen`() {
        assertEquals(92f, headerScroll(end = 600f, scrolled = 0f, height = 540f, after = 32f))
        assertEquals(-108f, headerScroll(end = 600f, scrolled = 200f, height = 540f, after = 32f))
    }
}
