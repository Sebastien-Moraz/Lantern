// Encryption of the access tokens kept on the device: AES-GCM, under a key of the Android
// Keystore (which never leaves it). The key is injected, so the format is tested on the PC.
package app.lantern.tv.jellyfin

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Both throw when they cannot do it. */
interface TokenCipher {
    fun encrypt(plain: String): String
    fun decrypt(sealed: String): String
}

private const val TRANSFORMATION = "AES/GCM/NoPadding"
private const val IV_BYTES = 12
private const val TAG_BITS = 128

/**
 * Base64 of the IV followed by the ciphertext. `key(create)`: the key, made first if there
 * is none yet and `create` is set (never to decrypt: a new key could read nothing).
 */
class AesGcmTokenCipher(private val key: (create: Boolean) -> SecretKey) : TokenCipher {
    override fun encrypt(plain: String): String {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        // (the IV is drawn by the cipher: the Keystore refuses one chosen by the app)
        cipher.init(Cipher.ENCRYPT_MODE, key(true))
        val data = cipher.doFinal(plain.toByteArray())
        return Base64.getEncoder().encodeToString(cipher.iv + data)
    }

    override fun decrypt(sealed: String): String {
        val bytes = Base64.getDecoder().decode(sealed)
        require(bytes.size > IV_BYTES + TAG_BITS / 8) { "too short" }
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key(false), GCMParameterSpec(TAG_BITS, bytes, 0, IV_BYTES))
        return String(cipher.doFinal(bytes, IV_BYTES, bytes.size - IV_BYTES))
    }
}

private const val KEYSTORE = "AndroidKeyStore"
private const val KEY_ALIAS = "lantern.tokens"

/** The app's key in the Android Keystore. */
fun keystoreKey(create: Boolean): SecretKey {
    val store = KeyStore.getInstance(KEYSTORE).apply { load(null) }
    // (a key that is there but cannot be had now is not replaced: it would be lost for good)
    if (store.containsAlias(KEY_ALIAS)) return checkNotNull(store.getKey(KEY_ALIAS, null) as? SecretKey) { "key unreadable" }
    check(create) { "no key" }
    val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
    generator.init(
        KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build(),
    )
    return generator.generateKey()
}
