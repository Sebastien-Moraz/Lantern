package app.lantern.tv.player

import java.io.File
import java.nio.file.Files
import java.nio.file.attribute.PosixFilePermissions
import java.security.NoSuchAlgorithmException
import java.security.Provider
import java.security.Security
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** The bundle handed to mpv, from the authorities the PC running the tests trusts. */
class CaBundleTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val authorities = acceptedIssuers(null)

    private fun read(file: File): List<X509Certificate> = file.inputStream().use { input ->
        CertificateFactory.getInstance("X.509").generateCertificates(input).map { it as X509Certificate }
    }

    @Test
    fun `only the default authorities are trusted, never Android's whole store`() {
        // that store also lists the authorities the user installed, which OkHttp refuses
        var asked = false
        val spy = object : Provider("spy", 1.0, "") {
            init {
                putService(object : Service(this, "KeyStore", "AndroidCAStore", "spy", null, null) {
                    override fun newInstance(constructorParameter: Any?): Any {
                        asked = true
                        throw NoSuchAlgorithmException()
                    }
                })
            }
        }
        Security.addProvider(spy)
        try {
            assertEquals(authorities, trustedAuthorities())
            assertFalse(asked)
        } finally {
            Security.removeProvider(spy.name)
        }
    }

    @Test
    fun `the bundle holds every authority, in PEM`() {
        assertTrue(authorities.isNotEmpty())
        val file = writeBundle(File(folder.root, "ca.pem"), authorities)
        assertEquals(authorities.toSet(), read(file).toSet())

        val lines = file.readText().lines()
        assertEquals("-----BEGIN CERTIFICATE-----", lines.first())
        assertEquals("-----END CERTIFICATE-----", lines.dropLast(1).last())
        assertEquals("", lines.last())
        assertEquals(lines.count { it.startsWith("-----BEGIN") }, lines.count { it.startsWith("-----END") })
        assertTrue(lines.filterNot { it.startsWith("-----") }.all { it.length <= 64 && '\r' !in it })
    }

    @Test
    fun `an authority given twice is written once`() {
        val two = authorities.distinct().take(2)
        assertEquals(two, read(writeBundle(File(folder.root, "ca.pem"), two + two.reversed())))
    }

    @Test
    fun `the bundle is private and replaces the previous one whole`() {
        val file = File(folder.root, "ca.pem").apply { writeText("old") }
        writeBundle(file, authorities.take(1))
        assertEquals(authorities.take(1), read(file))
        assertEquals("rw-------", PosixFilePermissions.toString(Files.getPosixFilePermissions(file.toPath())))
        assertEquals(listOf("ca.pem"), folder.root.list()!!.toList())
    }

    @Test
    fun `without any authority there is no bundle`() {
        val file = File(folder.root, "ca.pem")
        assertThrows(IllegalStateException::class.java) { writeBundle(file, emptyList()) }
        assertFalse(file.exists())
    }
}
