package `in`.drhost.wireferry

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.Log
import java.security.KeyStore
import java.security.UnrecoverableKeyException
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.wireferry_android.KeySealer
import uniffi.wireferry_android.KeySealerException

/**
 * Encrypts the file with this phone's identity, using a key that never leaves
 * the Android Keystore: a copy of the file is of no use elsewhere.
 */
class DeviceKey : KeySealer {
    override fun seal(plain: ByteArray): ByteArray = answer {
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(Cipher.ENCRYPT_MODE, key() ?: createKey())
        cipher.iv + cipher.doFinal(plain)
    }

    override fun unseal(sealed: ByteArray): ByteArray = answer {
        if (sealed.size <= IV_BYTES) throw KeySealerException.Lost()
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(
            Cipher.DECRYPT_MODE,
            key() ?: throw KeySealerException.Lost(),
            GCMParameterSpec(TAG_BITS, sealed, 0, IV_BYTES),
        )
        cipher.doFinal(sealed, IV_BYTES, sealed.size - IV_BYTES)
    }

    private fun key(): SecretKey? =
        KeyStore.getInstance(STORE).apply { load(null) }.getKey(ALIAS, null) as SecretKey?

    private fun createKey(): SecretKey {
        val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE)
        generator.init(
            KeyGenParameterSpec.Builder(ALIAS, purposes)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    /** The Keystore is another process, which can be busy: tried three times. */
    private fun answer(work: () -> ByteArray): ByteArray {
        var problem: Exception? = null
        repeat(3) { attempt ->
            if (attempt > 0) Thread.sleep(100)
            try {
                return work()
            } catch (e: KeySealerException) {
                throw e
            } catch (e: Exception) {
                problem = e
            }
        }
        Log.w("WireFerry", "the Keystore didn't work", problem)
        throw when (problem) {
            is AEADBadTagException, is KeyPermanentlyInvalidatedException, is UnrecoverableKeyException ->
                KeySealerException.Lost()
            else -> KeySealerException.Unavailable()
        }
    }

    private companion object {
        const val STORE = "AndroidKeyStore"
        const val ALIAS = "device-key"
        const val CIPHER = "AES/GCM/NoPadding"
        const val IV_BYTES = 12
        const val TAG_BITS = 128
    }
}
