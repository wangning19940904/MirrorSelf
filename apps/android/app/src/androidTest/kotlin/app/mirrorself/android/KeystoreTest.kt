package app.mirrorself.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import app.mirrorself.android.data.KeystoreSealer
import app.mirrorself.android.data.SealedFiles
import java.io.File
import java.security.GeneralSecurityException
import java.security.KeyStore
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** With a key and a folder of its own, so the app's sign-in is left alone. */
@RunWith(AndroidJUnit4::class)
class KeystoreTest {
    private val alias = "mirrorself.test"
    private val folder = File(InstrumentationRegistry.getInstrumentation().targetContext.noBackupFilesDir, "sealed-test")
    private val sealer = KeystoreSealer(alias)
    private val files = SealedFiles(folder, sealer)

    @After
    fun clean() {
        folder.deleteRecursively()
        KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry(alias)
    }

    @Test
    fun what_is_kept_comes_back_and_is_not_readable_in_the_file() {
        val text = """{"token":"mss_made-up-token"}"""
        assertTrue(files.write("account", text))
        assertEquals(text, files.read("account"))
        assertFalse(File(folder, "account").readBytes().decodeToString().contains("made-up"))
        assertEquals(listOf("account"), folder.list()?.toList())
    }

    @Test
    fun the_same_text_is_never_sealed_the_same_way_twice() {
        val plain = "made up".encodeToByteArray()
        val first = sealer.seal(plain, "a")
        assertFalse(first.contentEquals(sealer.seal(plain, "a")))
        assertArrayEquals(plain, sealer.open(first, "a"))
    }

    @Test
    fun a_changed_or_renamed_file_counts_as_absent() {
        files.write("account", "made up")
        val sealed = File(folder, "account")
        sealed.copyTo(File(folder, "pending-sign-in"))
        assertNull(files.read("pending-sign-in"))
        sealed.writeBytes(sealed.readBytes().also { it[it.lastIndex] = (it.last() + 1).toByte() })
        assertNull(files.read("account"))
    }

    @Test
    fun the_key_cannot_be_taken_out_of_the_keystore() {
        sealer.seal(byteArrayOf(1), "a")
        assertNull(KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.getKey(alias, null).encoded)
        assertThrows(GeneralSecurityException::class.java) { KeystoreSealer("mirrorself.absent").open(ByteArray(40), "a") }
    }
}
