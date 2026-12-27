package app.lantern.tv.player

import app.lantern.tv.jellyfin.TrickplayInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TrickplayTest {
    @Test
    fun `only the last sheets used are kept, the others are released`() {
        val released = mutableListOf<String>()
        val sheets = SheetCache<String> { released += it }
        for (i in 0 until MAX_SHEETS) sheets[i] = "sheet $i"
        assertEquals(emptyList<String>(), released)
        // (used again: no longer the oldest one)
        assertEquals("sheet 0", sheets[0])
        sheets[MAX_SHEETS] = "new"
        assertEquals(listOf("sheet 1"), released)
        assertFalse(1 in sheets)
        assertTrue(0 in sheets && MAX_SHEETS in sheets)
    }

    @Test
    fun `a sheet replaced and those left at the end are released once`() {
        val released = mutableListOf<String>()
        val sheets = SheetCache<String>(3) { released += it }
        sheets[0] = "a"
        sheets[0] = "b"
        sheets[1] = "c"
        sheets.clear()
        sheets.clear()
        assertEquals(listOf("a", "b", "c"), released)
        assertNull(sheets[0])
    }

    @Test
    fun `the next sheet is read ahead, up to the last one`() {
        val info = TrickplayInfo(320, 180, 10, 10, thumbnailCount = 250, interval = 10_000)
        assertEquals(1, info.sheetAfter(0))
        assertEquals(2, info.sheetAfter(199))
        assertNull(info.sheetAfter(200))
        assertNull(info.copy(thumbnailCount = 100).sheetAfter(50))
    }
}
