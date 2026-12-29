package app.rustycrew

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import app.rustycrew.core.Keystore
import app.rustycrew.core.ShellException
import java.security.GeneralSecurityException
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.ProviderException
import java.security.Signature
import java.security.spec.ECGenParameterSpec

internal const val ANDROID_KEYSTORE = "AndroidKeyStore"

internal fun keystore(): KeyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }

/** One P-256 key for each machine. None can be exported. */
class PhoneKeys(private val context: Context) : Keystore {
    override fun create(alias: String): ByteArray = guarded {
        try {
            generate(alias, strongBox = true)
        } catch (_: StrongBoxUnavailableException) {
            generate(alias, strongBox = false)
        }
    }

    // No unlock is asked for each use: the connection returns while the phone is locked.
    private fun generate(alias: String, strongBox: Boolean): ByteArray {
        val spec = KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN)
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setIsStrongBoxBacked(strongBox)
            .build()
        val generator = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, ANDROID_KEYSTORE)
        generator.initialize(spec)
        return generator.generateKeyPair().public.encoded
    }

    override fun sign(alias: String, message: ByteArray): ByteArray = guarded {
        val key = keystore().getKey(alias, null) as? PrivateKey
            ?: throw GeneralSecurityException(context.getString(R.string.machine_key_gone))
        Signature.getInstance("SHA256withECDSA").run {
            initSign(key)
            update(message)
            sign()
        }
    }

    override fun delete(alias: String) = guarded { keystore().deleteEntry(alias) }
}

/** The core knows only one kind of failure of the shell. */
internal fun <T> guarded(call: () -> T): T = try {
    call()
} catch (error: GeneralSecurityException) {
    throw failure(error)
} catch (error: ProviderException) {
    // What the Keystore throws when the hardware fails.
    throw failure(error)
} catch (error: java.io.IOException) {
    throw failure(error)
}

private fun failure(error: Exception) =
    ShellException.Failed(error.message ?: error.javaClass.simpleName)
