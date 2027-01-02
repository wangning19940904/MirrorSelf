package app.mirrorself.android.data

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Encrypts for this device. [name] is bound in, so one file cannot pass for another. */
interface Sealer {
    @Throws(GeneralSecurityException::class)
    fun seal(plain: ByteArray, name: String): ByteArray

    @Throws(GeneralSecurityException::class)
    fun open(sealed: ByteArray, name: String): ByteArray
}

/** AES-256-GCM with a key that is made in the Android Keystore and never leaves it. */
class KeystoreSealer(private val alias: String = "mirrorself.local") : Sealer {
    override fun seal(plain: ByteArray, name: String): ByteArray {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key() ?: newKey())
        cipher.updateAAD(name.toByteArray())
        return cipher.iv + cipher.doFinal(plain)
    }

    override fun open(sealed: ByteArray, name: String): ByteArray {
        if (sealed.size <= IV_BYTES) throw GeneralSecurityException("too short")
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(
            Cipher.DECRYPT_MODE,
            key() ?: throw GeneralSecurityException("no key"),
            GCMParameterSpec(TAG_BITS, sealed, 0, IV_BYTES),
        )
        cipher.updateAAD(name.toByteArray())
        return cipher.doFinal(sealed, IV_BYTES, sealed.size - IV_BYTES)
    }

    private fun key(): SecretKey? = KeyStore.getInstance(STORE).apply { load(null) }.getKey(alias, null) as SecretKey?

    private fun newKey(): SecretKey = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE).apply {
        init(
            KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
    }.generateKey()

    private companion object {
        const val STORE = "AndroidKeyStore"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_BYTES = 12
        const val TAG_BITS = 128
    }
}

/**
 * The few things the app keeps: which home, its token, and a sign-in that is
 * still in the browser. A file that cannot be read any more counts as absent.
 */
class SealedFiles(private val folder: File, private val sealer: Sealer) {
    fun read(name: String): String? = try {
        File(folder, name).takeIf { it.exists() }?.readBytes()?.let { sealer.open(it, name).decodeToString() }
    } catch (_: IOException) {
        null
    } catch (_: GeneralSecurityException) {
        null
    }

    /** False if this device could not keep it; the caller still has it in memory. */
    fun write(name: String, text: String): Boolean = try {
        val sealed = sealer.seal(text.encodeToByteArray(), name)
        folder.mkdirs()
        val fresh = File(folder, "$name.new")
        FileOutputStream(fresh).use {
            it.write(sealed)
            it.fd.sync()
        }
        fresh.renameTo(File(folder, name))
    } catch (_: IOException) {
        false
    } catch (_: GeneralSecurityException) {
        false
    }

    fun delete(name: String) {
        File(folder, name).delete()
    }
}
