package app.rustycrew

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import app.rustycrew.core.Vault
import java.io.File
import java.io.FileNotFoundException
import java.security.GeneralSecurityException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

private const val ALIAS = "vault"
private const val NONCE_BYTES = 12
private const val TAG_BITS = 128

/** The list of machines: a nonce, then AES-256-GCM under a key that cannot be exported. */
class PhoneVault(file: File, private val context: Context) : Vault {
    private val file = AtomicFile(file)

    override fun load(): ByteArray? = guarded {
        val sealed = try {
            file.readFully()
        } catch (_: FileNotFoundException) {
            return@guarded null
        }
        if (sealed.size <= NONCE_BYTES) {
            throw GeneralSecurityException(context.getString(R.string.file_cut_short))
        }
        val nonce = GCMParameterSpec(TAG_BITS, sealed, 0, NONCE_BYTES)
        val key = key() ?: throw GeneralSecurityException(context.getString(R.string.vault_key_gone))
        cipher().run {
            init(Cipher.DECRYPT_MODE, key, nonce)
            doFinal(sealed, NONCE_BYTES, sealed.size - NONCE_BYTES)
        }
    }

    override fun save(bytes: ByteArray) = guarded {
        val cipher = cipher()
        // The Keystore chooses a fresh nonce each time.
        cipher.init(Cipher.ENCRYPT_MODE, key() ?: newKey())
        val sealed = cipher.iv + cipher.doFinal(bytes)
        val stream = file.startWrite()
        try {
            stream.write(sealed)
            file.finishWrite(stream)
        } catch (error: java.io.IOException) {
            file.failWrite(stream)
            throw error
        }
    }

    private fun cipher() = Cipher.getInstance("AES/GCM/NoPadding")

    private fun key() = keystore().getKey(ALIAS, null) as SecretKey?

    private fun newKey(): SecretKey {
        val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val spec = KeyGenParameterSpec.Builder(ALIAS, purposes)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE).run {
            init(spec)
            generateKey()
        }
    }
}
