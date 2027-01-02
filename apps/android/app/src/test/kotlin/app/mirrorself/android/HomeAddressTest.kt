package app.mirrorself.android

import app.mirrorself.android.core.HomeAddress
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeAddressTest {
    private fun ok(typed: String, emulator: Boolean = false) =
        when (val p = HomeAddress.parse(typed, emulator)) {
            is HomeAddress.Parsed.Ok -> p.address.toString()
            is HomeAddress.Parsed.Refused -> throw AssertionError("$typed: ${p.why}")
        }

    private fun refused(typed: String, emulator: Boolean = false): String =
        when (val p = HomeAddress.parse(typed, emulator)) {
            is HomeAddress.Parsed.Ok -> throw AssertionError("$typed was accepted as ${p.address}")
            is HomeAddress.Parsed.Refused -> p.why
        }

    @Test
    fun `https addresses are reduced to scheme, host and port`() {
        assertEquals("https://home.example.com", ok("https://home.example.com"))
        assertEquals("https://home.example.com", ok("  HTTPS://Home.Example.COM:443/ \n"))
        assertEquals("https://home.example.com:8443", ok("https://home.example.com:8443"))
        assertEquals("https://home.example.com", ok("https://home.example.com/#/overview"))
        assertEquals("https://xn--bcher-kva.example", ok("https://bücher.example"))
    }

    @Test
    fun `a missing scheme means https, and plain http on this device`() {
        assertEquals("https://home.example.com", ok("home.example.com"))
        assertEquals("http://127.0.0.1:12500", ok("127.0.0.1:12500"))
        assertEquals("http://localhost:12500", ok("localhost:12500"))
        assertEquals("http://[::1]:12500", ok("[::1]:12500"))
    }

    @Test
    fun `plain http reaches this device only`() {
        for (host in listOf("localhost", "127.0.0.1", "[::1]")) assertEquals("http://$host:12500", ok("http://$host:12500"))
        for (typed in listOf(
            "http://home.example.com", "http://192.168.1.20:12500", "http://0.0.0.0:12500", "http://127.0.0.1.example.com",
            "http://localhost.example.com", "http://127.0.0.2:12500", "http://localhost.", "http://[::2]:12500", "http://example.com\\@127.0.0.1",
        )) {
            assertTrue(typed, refused(typed).contains("https://"))
        }
    }

    @Test
    fun `the emulator's computer is plain in debug builds only`() {
        assertEquals("http://10.0.2.2:12500", ok("http://10.0.2.2:12500", emulator = true))
        assertEquals("http://10.0.2.2:12500", ok("10.0.2.2:12500", emulator = true))
        refused("http://10.0.2.2:12500")
        refused("http://10.0.2.3:12500", emulator = true)
    }

    @Test
    fun `anything besides an origin is refused`() {
        for (typed in listOf(
            "", "   ", "https://", "https:///", "ftp://home.example.com", "javascript://home.example.com/%0aalert(1)", "file:///etc/hosts",
            "https://me:secret@home.example.com", "https://me@home.example.com", "https://home.example.com/v1", "https://home.example.com/?x=1",
            "https://home example.com", "https://home.example.com:99999", "app.mirrorself:/signed-in?code=1",
        )) {
            refused(typed)
        }
    }

    @Test
    fun `no refusal repeats a password`() {
        assertTrue("secret" !in refused("https://me:secret@home.example.com"))
    }

    @Test
    fun `paths are added below the root and escaped`() {
        val home = (HomeAddress.parse("https://home.example.com:8443") as HomeAddress.Parsed.Ok).address
        assertEquals("https://home.example.com:8443/v1/metrics/ms:steps/series", home.resolve("v1/metrics/ms:steps/series").build().toString())
        assertEquals("https://home.example.com:8443/v1/review/a%3Fb%23c", home.resolve("v1/review/a?b#c").build().toString())
    }
}
