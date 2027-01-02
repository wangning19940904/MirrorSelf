package app.mirrorself.android

import app.mirrorself.android.core.get
import app.mirrorself.android.core.int
import app.mirrorself.android.core.parseJson
import app.mirrorself.android.data.HomeApi
import app.mirrorself.android.data.HomeError
import app.mirrorself.android.data.Http
import app.mirrorself.android.data.Sent
import app.mirrorself.android.data.Session
import app.mirrorself.android.data.SignInRequired
import app.mirrorself.android.ui.correction
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeApiTest {
    private val home = StubHome()
    private var refused = 0
    private val api = HomeApi(Http(), Session(home.address, StubHome.API_TOKEN, google = false, email = null)) { refused++ }

    @After
    fun close() = home.close()

    private fun message(block: suspend () -> Unit): String = runBlocking {
        try {
            block()
            throw AssertionError("no error")
        } catch (e: HomeError) {
            e.message!!
        }
    }

    @Test
    fun `the token goes in a header and never in the address`() = runBlocking {
        assertEquals(1, api.get("overview", "a" to "x & y", "none" to null)["raw_objects"]["count"].int)
        val request = home.requests.single()
        assertEquals("Bearer ${StubHome.API_TOKEN}", request.headers["Authorization"])
        assertEquals("/v1/overview?a=x%20%26%20y", request.target)
    }

    @Test
    fun `a redirect is an error, and the token does not follow it`() {
        StubHome().use { other ->
            home.override = { StubHome.json(307, "", "Location" to "${other.address}/v1/overview") }
            assertTrue("another page" in message { api.get("overview") })
            assertTrue(other.requests.isEmpty())
        }
    }

    @Test
    fun `nothing is cached`() = runBlocking {
        home.override = { StubHome.json(200, "{}", "Cache-Control" to "max-age=3600", "ETag" to "1") }
        repeat(2) { api.get("overview") }
        assertEquals(2, home.requests.size)
        assertNull(home.requests[1].headers["If-None-Match"])
    }

    @Test
    fun `errors are the home's own sentence, or one for the status`() {
        home.override = { StubHome.json(409, """{"error":"lab value 'x' is confirmed and cannot be reviewed"}""") }
        assertEquals("lab value 'x' is confirmed and cannot be reviewed", message { api.get("review") })
        home.override = { StubHome.json(502, "<html>bad gateway</html>") }
        assertTrue("502" in message { api.get("review") })
        home.override = { StubHome.json(200, "<html>sign in</html>") }
        assertEquals("This address did not answer like a MirrorSelf home.", message { api.get("review") })
        home.override = { StubHome.json(401, "") }
        message { api.get("review") }
        assertEquals(1, refused)
    }

    @Test
    fun `a file is sent as it is, with its name`() = runBlocking {
        val bytes = ByteArray(200_000) { it.toByte() }
        for (length in listOf(bytes.size.toLong(), -1L)) {
            assertEquals(Sent("stored, a checkup report with 11 values, 2 more to review", ok = true), api.upload("体检 1.pdf", length, ByteArrayInputStream(bytes)))
            val request = home.requests.last()
            assertEquals("%E4%BD%93%E6%A3%80%201.pdf", request.headers["X-File-Name"])
            assertTrue(request.body!!.toByteArray().contentEquals(bytes))
        }
    }

    @Test
    fun `a file that breaks off is an error and not a crash`() {
        val torn = object : InputStream() {
            override fun read(): Int = throw IllegalStateException("the other app is gone")
        }
        assertTrue("broke off" in message { api.upload("a", -1, torn) })
    }

    @Test
    fun `what the home says about an upload`() {
        fun sent(json: String) = HomeApi.sent(parseJson(json)!!)
        assertEquals(Sent("already here", true), sent("""{"created":false}"""))
        assertEquals(Sent("stored, an imaging study", true), sent("""{"created":true,"recognition":{"recognised":true,"as":"imaging_study","pending_review":1}}"""))
        assertEquals(Sent("stored, a checkup report with 1 value", true), sent("""{"created":true,"recognition":{"recognised":true,"results":1}}"""))
        assertEquals(Sent("stored; processing reported: no such column", false), sent("""{"created":true,"recognition":{"recognised":false},"errors":[{"error":"no such column"}]}"""))
    }

    @Test
    fun `an original comes with its name and every byte`() = runBlocking {
        home.override = { StubHome.json(200, "%PDF-1.7", "Content-Type" to "application/pdf", "Content-Disposition" to "attachment; filename=\"a.pdf\"") }
        val out = ByteArrayOutputStream()
        api.original("abc", "fallback").use {
            assertEquals("a.pdf", it.name)
            assertEquals("application/pdf", it.mime)
            it.copyTo(out)
        }
        assertEquals("%PDF-1.7", out.toString())
        home.override = { StubHome.json(401, "") }
        try {
            api.original("abc", null)
            throw AssertionError()
        } catch (_: SignInRequired) {
        }
    }

    @Test
    fun `corrections send the digits that were typed`() {
        assertEquals("""{"action":"edit","value":1.015}""", correction("1.015", "", "", words = false).toString())
        assertEquals("""{"action":"edit","value":1.50,"unit":"mmol/L"}""", correction("1.50", " mmol/L ", "mg/dL", words = false).toString())
        assertEquals("""{"action":"edit","value_text":"阴性"}""", correction("阴性", "", "", words = true).toString())
        assertEquals("""{"action":"edit","value":3}""", correction("3", "", "", words = true).toString())
        assertNull(correction("1,015", "", "", words = false))
        assertNull(correction("", "mg/dL", "mg/dL", words = false))
    }
}
