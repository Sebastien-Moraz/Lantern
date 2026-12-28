// The authorities the device trusts, as a PEM file: mpv checks the HTTPS servers with its own
// TLS library, which cannot read Android's certificate store.
package app.lantern.tv.player

import android.content.Context
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.KeyStore
import java.security.cert.X509Certificate
import java.util.Base64
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

private const val BUNDLE_NAME = "ca-bundle.pem"

/** Written by this process: the store takes a moment to read on a TV box. */
private var exported: File? = null
private val lock = Any()

/**
 * The file of the trusted authorities, written once per run of the app (an authority disabled or
 * enabled in Android's settings counts from the next one). Throws if it cannot be written.
 */
internal fun caBundle(context: Context): File = synchronized(lock) {
    exported?.takeIf { it.isFile }
        ?: writeBundle(File(context.noBackupFilesDir, BUNDLE_NAME), trustedAuthorities()).also { exported = it }
}

/**
 * The authorities of the app's default trust, the one its API calls (OkHttp) use: those of the
 * system, without the ones the user installed. A server is then trusted by both or by neither.
 * One user authority that mbedTLS cannot parse would also make FFmpeg refuse the whole file.
 */
internal fun trustedAuthorities(): List<X509Certificate> = acceptedIssuers(null)

/** The authorities `store` trusts; `null`: the default ones. */
internal fun acceptedIssuers(store: KeyStore?): List<X509Certificate> =
    TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
        .apply { init(store) }
        .trustManagers.filterIsInstance<X509TrustManager>()
        .flatMap { it.acceptedIssuers.asList() }

/** The certificates in PEM, each of them once. */
internal fun pemBundle(certificates: List<X509Certificate>): String {
    val base64 = Base64.getMimeEncoder(64, "\n".toByteArray())
    return certificates.map { base64.encodeToString(it.encoded) }.distinct().joinToString("") {
        "-----BEGIN CERTIFICATE-----\n$it\n-----END CERTIFICATE-----\n"
    }
}

/**
 * Writes the bundle to `file`, readable by the app alone. It takes the place of the previous one
 * at once: a player still running never sees half of it.
 */
internal fun writeBundle(file: File, certificates: List<X509Certificate>): File {
    check(certificates.isNotEmpty()) { "no trusted authority" }
    // (`Files`, unlike `File`, creates it for its owner only from the start)
    val partial = Files.createTempFile(file.parentFile!!.toPath(), file.name, ".tmp")
    try {
        Files.write(partial, pemBundle(certificates).toByteArray())
        Files.move(partial, file.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
    } finally {
        Files.deleteIfExists(partial)
    }
    return file
}
