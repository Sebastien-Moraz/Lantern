package app.lantern.tv.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SoundTest {
    @Test
    fun `the setting survives being saved`() {
        val sound = Sound(passthrough = false, dialogue = true, night = true)
        assertEquals(sound, Sound.decode(sound.encode()))
        assertTrue(sound.decoded)
    }

    @Test
    fun `an unreadable setting gives the default one`() {
        assertEquals(Sound(), Sound.decode(null))
        assertEquals(Sound(), Sound.decode("true"))
    }
}
