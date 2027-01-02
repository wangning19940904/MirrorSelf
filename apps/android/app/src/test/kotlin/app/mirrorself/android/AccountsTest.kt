package app.mirrorself.android

import app.mirrorself.android.core.PendingSignIn
import app.mirrorself.android.core.SignInMessages
import app.mirrorself.android.data.Accounts
import app.mirrorself.android.data.HomeApi
import app.mirrorself.android.data.HomeError
import app.mirrorself.android.data.Http
import app.mirrorself.android.data.SealedFiles
import app.mirrorself.android.data.SignIn
import app.mirrorself.android.data.SignInRequired
import java.io.File
import kotlinx.coroutines.runBlocking
import okhttp3.HttpUrl.Companion.toHttpUrl
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class AccountsTest {
    @get:Rule
    val folder = TemporaryFolder()
    private val home = StubHome()
    private val sealer = TestSealer()
    private var time = 1_000_000_000L

    @After
    fun close() = home.close()

    /** A new process: nothing but the files is left. */
    private fun process() = Accounts(SealedFiles(folder.root, sealer), Http(), now = { time })

    private fun Accounts.out() = state.value as SignIn.Out

    private fun Accounts.session() = (state.value as SignIn.In).session

    private suspend fun error(block: suspend () -> Unit): String = try {
        block()
        throw AssertionError("no error")
    } catch (e: HomeError) {
        e.message!!
    }

    private fun exchanges() = home.requests.count { it.url.encodedPath == "/v1/auth/token" }

    @Test
    fun `signs in with Google and is still signed in after a restart`() = runBlocking {
        val app = process()
        app.load()
        assertTrue(app.offersGoogle(home.address))
        app.finishGoogle(home.approve(app.startGoogle(home.address, "Pixel")))
        assertEquals("owner@example.com", app.session().email)
        assertTrue(app.session().google)
        val again = process()
        again.load()
        assertEquals(app.session(), again.session())
    }

    @Test
    fun `the page to open follows the contract`() = runBlocking {
        val app = process()
        app.load()
        val first = app.startGoogle(home.address, " Made\u0007 up ${"phone ".repeat(20)}").toHttpUrl()
        val second = app.startGoogle(home.address, "Pixel").toHttpUrl()
        assertEquals("/auth/google/start", first.encodedPath)
        assertEquals(setOf("client", "challenge", "state", "device"), first.queryParameterNames)
        assertEquals("android", first.queryParameter("client"))
        assertTrue(first.queryParameter("device")!!.let { it.startsWith("Made up phone") && it.length <= 64 })
        assertTrue(Regex("[A-Za-z0-9_-]{43}").matches(first.queryParameter("challenge")!!))
        assertNotEquals(first.queryParameter("challenge"), second.queryParameter("challenge"))
        assertNotEquals(first.queryParameter("state"), second.queryParameter("state"))
    }

    @Test
    fun `a sign-in survives the process being killed while the browser is in front`() = runBlocking {
        val returned = process().let {
            it.load()
            home.approve(it.startGoogle(home.address, "Pixel"))
        }
        // The browser starts the new process before anything else was loaded.
        val fresh = process()
        fresh.finishGoogle(returned)
        assertEquals(home.address, fresh.session().home)
    }

    @Test
    fun `neither the verifier nor the token is readable on disk`() = runBlocking {
        val app = process()
        app.load()
        val page = app.startGoogle(home.address, "Pixel")
        val verifier = PendingSignIn.fromJson(SealedFiles(folder.root, sealer).read("pending-sign-in")!!)!!.verifier
        fun onDisk() = folder.root.walk().filter(File::isFile).joinToString { it.readText(Charsets.ISO_8859_1) }
        assertFalse(verifier in onDisk())
        app.finishGoogle(home.approve(page))
        assertFalse(app.session().token in onDisk())
        assertNull(SealedFiles(folder.root, sealer).read("pending-sign-in"))
        assertFalse(app.session().token in app.state.value.toString())
    }

    @Test
    fun `another state signs nobody in and does not end the attempt`() = runBlocking {
        val app = process()
        app.load()
        val page = app.startGoogle(home.address, "Pixel")
        val right = home.approve(page)
        for (wrong in listOf(
            right.substringBefore("&state=") + "&state=" + "x".repeat(43), "app.mirrorself:/signed-in?error=cancelled&state=" + "x".repeat(43),
            "app.mirrorself:/signed-in?code=abc", "app.mirrorself:/elsewhere", null,
        )) {
            app.finishGoogle(wrong)
            assertEquals(SignInMessages.NOT_OURS, app.out().message)
        }
        assertEquals(0, exchanges())
        app.finishGoogle(right)
        assertTrue(app.state.value is SignIn.In)
    }

    @Test
    fun `an answer counts once, and only for the newest attempt`() = runBlocking {
        val app = process()
        app.load()
        val old = home.approve(app.startGoogle(home.address, "Pixel"))
        val new = home.approve(app.startGoogle(home.address, "Pixel"))
        app.finishGoogle(old)
        assertEquals(SignInMessages.NOT_OURS, app.out().message)
        app.finishGoogle(new)
        val session = app.session()
        app.finishGoogle(new)
        assertEquals(session, app.session())
        assertEquals(1, exchanges())
    }

    @Test
    fun `every way it can fail says so and keeps the address`() = runBlocking {
        val app = process()
        app.load()
        fun state(page: String) = page.toHttpUrl().queryParameter("state")
        app.finishGoogle("app.mirrorself:/signed-in?error=not_allowed&state=${state(app.startGoogle(home.address, "Pixel"))}")
        assertEquals(SignInMessages.forCode("not_allowed"), app.out().message)
        assertEquals(home.address.toString(), app.out().address)

        app.finishGoogle("app.mirrorself:/signed-in?code=made-up&state=${state(app.startGoogle(home.address, "Pixel"))}")
        assertEquals(SignInMessages.forCode("invalid_code"), app.out().message)

        home.override = { StubHome.json(429, """{"error":"slow down","code":"rate_limited"}""", "Retry-After" to "30") }
        app.finishGoogle(home.approve(app.startGoogle(home.address, "Pixel")))
        assertEquals(SignInMessages.tooMany(30), app.out().message)
        home.override = { null }

        val late = home.approve(app.startGoogle(home.address, "Pixel"))
        time += PendingSignIn.LIFETIME_MS + 1
        app.finishGoogle(late)
        assertEquals(SignInMessages.TOO_LATE, app.out().message)
        assertFalse(app.finishing.value)
    }

    @Test
    fun `an older home offers the token only, and something else is no home`() = runBlocking {
        val app = process()
        StubHome(google = false).use { assertFalse(app.offersGoogle(it.address)) }
        home.override = { StubHome.json(200, "<html>hello</html>") }
        assertEquals("There is no MirrorSelf home at this address.", error { app.offersGoogle(home.address) })
        home.override = { StubHome.json(302, "", "Location" to "https://login.example.com") }
        assertTrue("sign-in in front of it" in error { app.offersGoogle(home.address) })
        home.close()
        assertTrue("Nothing answers" in error { app.offersGoogle(home.address) })
    }

    @Test
    fun `the API token is tried before it is kept`() = runBlocking {
        val app = process()
        app.load()
        assertEquals("That token was not accepted.", error { app.useToken(home.address, "wrong") })
        assertTrue("not an API token" in error { app.useToken(home.address, "two words") })
        home.override = { StubHome.json(403, """{"error":"upload only"}""") }
        assertEquals("That credential can only upload files. Use the API token.", error { app.useToken(home.address, "upload") })
        home.override = { null }
        assertTrue(app.state.value is SignIn.Out)
        app.useToken(home.address, " ${StubHome.API_TOKEN}\n")
        assertEquals(StubHome.API_TOKEN, app.session().token)
        assertFalse(app.session().google)
    }

    @Test
    fun `a 401 forgets the token and goes back to the sign-in screen`() = runBlocking {
        val app = process()
        app.load()
        app.finishGoogle(home.approve(app.startGoogle(home.address, "Pixel")))
        val session = app.session()
        home.tokens.clear()
        try {
            HomeApi(Http(), session, app::refused).get("overview")
            fail()
        } catch (_: SignInRequired) {
        }
        assertEquals(SignInMessages.ENDED, app.out().message)
        val again = process()
        again.load()
        assertEquals(home.address.toString(), again.out().address)

        // A late answer to the old token must not end a newer sign-in.
        home.tokens += StubHome.API_TOKEN
        app.useToken(home.address, StubHome.API_TOKEN)
        app.refused(session)
        assertTrue(app.state.value is SignIn.In)
    }

    @Test
    fun `signing out ends the session at the home, and the token is gone even if the home is`() = runBlocking {
        val app = process()
        app.load()
        app.finishGoogle(home.approve(app.startGoogle(home.address, "Pixel")))
        val token = app.session().token
        app.signOut()
        assertNull(app.out().message)
        assertFalse(token in home.tokens)

        app.finishGoogle(home.approve(app.startGoogle(home.address, "Pixel")))
        home.override = { StubHome.json(502, "") }
        app.signOut()
        assertTrue("30 days" in app.out().message!!)
        val again = process()
        again.load()
        assertTrue(again.state.value is SignIn.Out)
    }

    @Test
    fun `works until it is closed where the key store does not, and a file that cannot be read is no sign-in`() = runBlocking {
        sealer.broken = true
        val app = process()
        app.load()
        app.finishGoogle(home.approve(app.startGoogle(home.address, "Pixel")))
        assertTrue(app.state.value is SignIn.In)
        sealer.broken = false
        app.useToken(home.address, StubHome.API_TOKEN)
        // One file in the place of another is not accepted either.
        File(folder.root, "account").renameTo(File(folder.root, "pending-sign-in"))
        assertNull(SealedFiles(folder.root, sealer).read("pending-sign-in"))
        sealer.broken = true
        val again = process()
        again.load()
        assertEquals(SignIn.Out(), again.state.value)
    }
}
