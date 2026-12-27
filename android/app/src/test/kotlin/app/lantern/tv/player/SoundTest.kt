package app.lantern.tv.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SoundTest {
    @Test
    fun `the setting survives being saved`() {
        val sound = Sound(passthrough = false, dialogue = true, night = true)
        assertEquals(sound, Sound.decode(sound.encode()))
        assertEquals(Sound(normalize = true), Sound.decode(Sound(normalize = true).encode()))
        assertTrue(sound.decoded)
    }

    @Test
    fun `a setting saved before the normalisation is still read`() {
        assertEquals(Sound(passthrough = true), Sound.decode("true,false,false"))
        assertEquals(Sound(passthrough = false, dialogue = true, night = true), Sound.decode("false,true,true"))
    }

    @Test
    fun `an unreadable setting gives the default one`() {
        assertEquals(Sound(), Sound.decode(null))
        assertEquals(Sound(), Sound.decode("true"))
        assertEquals(Sound(), Sound.decode("false,true,true,true,true"))
    }

    @Test
    fun `every treatment needs the decoded sound`() {
        assertFalse(Sound().decoded)
        assertTrue(Sound(dialogue = true).decoded)
        assertTrue(Sound(night = true).decoded)
        assertTrue(Sound(normalize = true).decoded)
    }

    @Test
    fun `a track goes out as it is only to an output that plays it`() {
        assertTrue(Sound(passthrough = true).sentAsIs(listOf("ac3")))
        assertFalse(Sound(passthrough = true).sentAsIs(emptyList()))
        assertFalse(Sound(passthrough = true, night = true).sentAsIs(listOf("ac3")))
        assertFalse(Sound().sentAsIs(listOf("ac3")))
    }

    @Test
    fun `the description only names what this build can do`() {
        assertEquals("décodé", Sound().describe(custom = true))
        assertEquals("flux d'origine", Sound(passthrough = true).describe(custom = true))
        assertEquals("décodé", Sound(passthrough = true).describe(custom = false))
        assertEquals("nuit · normalisé", Sound(night = true, normalize = true).describe(custom = true))
        assertEquals("nuit", Sound(night = true, normalize = true).describe(custom = false))
    }

    @Test
    fun `nothing to do gives no filter`() {
        assertEquals("", audioFilters(Sound(), "5.1"))
        // no centre channel to raise
        assertEquals("", audioFilters(Sound(dialogue = true), "stereo"))
        assertEquals("", audioFilters(Sound(dialogue = true), ""))
    }

    @Test
    fun `the dialogue boost raises the centre and keeps the layout`() {
        assertEquals(
            "pan=5.1(side)|c0=c0|c1=c1|c2=1.7*c2|c3=c3|c4=c4|c5=c5,alimiter=limit=-1dB:level=disabled",
            graph(audioFilters(Sound(dialogue = true), "5.1(side)")),
        )
        for ((layout, channels) in mapOf("3.0" to 3, "5.0" to 5, "5.1" to 6, "6.1" to 7, "7.0" to 7, "7.1" to 8)) {
            val pan = graph(audioFilters(Sound(dialogue = true), layout)).substringBefore(',')
            assertEquals(layout, channels, pan.split('|').size - 1)
        }
    }

    @Test
    fun `the night mode compresses then limits`() {
        assertEquals(
            "acompressor=threshold=-30dB:ratio=5:attack=10:release=300:makeup=11dB,alimiter=limit=-1dB:level=disabled",
            graph(audioFilters(Sound(night = true), "stereo")),
        )
    }

    @Test
    fun `the normalisation comes last and limits the peaks itself`() {
        assertEquals("loudnorm=I=-16:LRA=20:TP=-1.5,aresample=48000", graph(audioFilters(Sound(normalize = true), "stereo")))
        val all = graph(audioFilters(Sound(dialogue = true, night = true, normalize = true), "5.1"))
        assertEquals(listOf("pan", "acompressor", "loudnorm", "aresample"), all.split(',').map { it.substringBefore('=') })
    }

    /** The ffmpeg graph in an `af` value, whose announced length must be the real one. */
    private fun graph(af: String): String {
        val (length, graph) = af.removePrefix("lavfi=graph=%").split('%', limit = 2)
        assertEquals(length.toInt(), graph.toByteArray().size)
        return graph
    }
}
