package app.lantern.tv.ui

import app.lantern.tv.jellyfin.Item
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LibraryTest {
    private fun titles(ids: Iterable<Int>, name: String) = ids.map { Item(id = "$it", name = name) }

    @Test
    fun `a collection or a folder has the folder icon`() {
        for (kind in listOf("BoxSet", "Folder")) assertEquals(Icon.Folder, libraryIcon(Item(name = "Animaux", kind = kind)))
        assertEquals(Icon.Star, libraryIcon(Item(name = "Animés", kind = "CollectionFolder")))
    }

    @Test
    fun `playlists and their library have the playlist icon`() {
        assertEquals(Icon.Playlist, libraryIcon(Item(name = "Animation", kind = "Playlist")))
        assertEquals(Icon.Playlist, libraryIcon(Item(name = "Playlists", collectionType = "playlists")))
    }

    @Test
    fun `only the blocks on screen are loaded again`() {
        assertEquals(0, staleBlock(setOf(0, 1, 2), -2, 20))
        assertEquals(1, staleBlock(setOf(1, 2), PAGE - 5, PAGE + 10))
        assertNull(staleBlock(setOf(2), 0, 20))
    }

    @Test
    fun `a block is replaced in place only if it holds the same titles`() {
        val items = titles(0 until PAGE + 30, "old").toMutableList()
        // last block, partly loaded: the server knows more titles
        assertTrue(replaceBlock(items, PAGE, titles(PAGE until PAGE + 50, "new")))
        assertEquals(PAGE + 30, items.size)
        assertEquals("old" to "new", items[PAGE - 1].name to items[PAGE].name)
        // a title added, a title missing, a block that is no longer there
        assertFalse(replaceBlock(items, 0, titles(1..PAGE, "new")))
        assertFalse(replaceBlock(items, 0, titles(0 until PAGE - 1, "new")))
        assertFalse(replaceBlock(items, PAGE * 3, emptyList()))
        assertEquals("old", items[0].name)
    }

    @Test
    fun `titles in random order are replaced where they are`() {
        val items = titles(listOf(3, 1, 2, 0), "old").toMutableList()
        replaceTitles(items, titles(2..5, "new"))
        assertEquals(listOf("3" to "new", "1" to "old", "2" to "new", "0" to "old"), items.map { it.id to it.name })
    }
}
