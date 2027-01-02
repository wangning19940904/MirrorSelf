package app.mirrorself.android

import app.mirrorself.android.core.HomeAddress
import app.mirrorself.android.core.PendingSignIn
import app.mirrorself.android.core.Pkce
import app.mirrorself.android.core.SignInMessages
import app.mirrorself.android.core.SignInReturn
import app.mirrorself.android.core.SignedIn
import app.mirrorself.android.core.isToken
import app.mirrorself.android.core.offersGoogle
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SignInTest {
    private val state = "s".repeat(43)
    private val home = (HomeAddress.parse("https://home.example.com") as HomeAddress.Parsed.Ok).address

    @Test
    fun `the challenge is the one from RFC 7636`() {
        assertEquals("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM", Pkce.challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"))
    }

    @Test
    fun `verifier and state have the contract's shape and are new every time`() {
        val made = List(200) { Pkce.newVerifier() } + List(200) { Pkce.newState() }
        assertEquals(made.size, made.toSet().size)
        for (text in made) assertTrue(text, Regex("[A-Za-z0-9_-]{43}").matches(text))
        assertTrue(Regex("[A-Za-z0-9_-]{43}").matches(Pkce.challenge(made.first())))
    }

    @Test
    fun `a code and an error come back with the state`() {
        assertEquals(SignInReturn.Code("abc-123", state), SignInReturn.parse("app.mirrorself:/signed-in?code=abc-123&state=$state"))
        assertEquals(SignInReturn.Code("a+b/c=", state), SignInReturn.parse("APP.MirrorSelf:/signed-in?state=$state&code=a%2Bb%2Fc%3D"))
        assertEquals(SignInReturn.Failed("not_allowed", state), SignInReturn.parse("app.mirrorself:/signed-in?error=not_allowed&state=$state"))
        // A field the contract may add later does not get in the way.
        assertEquals(SignInReturn.Code("abc", state), SignInReturn.parse("app.mirrorself:/signed-in?code=abc&state=$state&version=2"))
    }

    @Test
    fun `anything else is malformed`() {
        for (address in listOf(
            null, "", "app.mirrorself:", "app.mirrorself:/", "app.mirrorself:/signed-in", "app.mirrorself:/signed-in?", "app.mirrorself:signed-in?code=a&state=$state",
            "app.mirrorself://signed-in?code=a&state=$state", "app.mirrorself://evil.example/signed-in?code=a&state=$state",
            "app.mirrorself:/signed-in/?code=a&state=$state", "app.mirrorself:/other?code=a&state=$state", "https:/signed-in?code=a&state=$state",
            "app.mirrorself:/signed-in?code=a", "app.mirrorself:/signed-in?state=$state", "app.mirrorself:/signed-in?code=&state=$state",
            "app.mirrorself:/signed-in?code=a&state=short", "app.mirrorself:/signed-in?code=a&state=${"s".repeat(129)}",
            "app.mirrorself:/signed-in?code=a&code=b&state=$state", "app.mirrorself:/signed-in?code=a&state=$state&state=$state",
            "app.mirrorself:/signed-in?code=a&error=expired&state=$state", "app.mirrorself:/signed-in?code=a%0ab&state=$state",
            "app.mirrorself:/signed-in?code=%zz&state=$state", "app.mirrorself:/signed-in?error=Some%20text&state=$state",
            "app.mirrorself:/signed-in#code=a&state=$state", "app.mirrorself:/signed-in?code=${"a".repeat(5000)}&state=$state",
        )) {
            assertEquals("$address", SignInReturn.Malformed, SignInReturn.parse(address))
        }
    }

    @Test
    fun `a pending sign-in is kept whole and ends after half an hour`() {
        val pending = PendingSignIn.start(home, now = 1_000_000)
        val read = PendingSignIn.fromJson(pending.toJson())!!
        assertEquals(pending, read)
        assertEquals(pending.verifier, read.verifier)
        assertFalse(read.expired(1_000_000))
        assertFalse(read.expired(1_000_000 + 29 * 60_000))
        assertTrue(read.expired(1_000_000 + 31 * 60_000))
        // A clock that was set back does not make it last for ever.
        assertTrue(read.expired(999_999))
        assertNotEquals(pending.verifier, PendingSignIn.start(home, 1_000_000).verifier)
        assertNotEquals(pending.state, PendingSignIn.start(home, 1_000_000).state)
        for (broken in listOf("", "{}", "[]", "nonsense", """{"home":"https://home.example.com","verifier":"v","state":"s"}""")) assertNull(PendingSignIn.fromJson(broken))
    }

    @Test
    fun `secrets do not print`() {
        val pending = PendingSignIn.start(home, 0)
        assertFalse(pending.verifier in "$pending" || pending.state in "$pending")
        assertFalse("mss_" in "${SignedIn("mss_abc", "owner@example.com")}")
        assertFalse("abc" in "${SignInReturn.Code("abc", state)}")
    }

    @Test
    fun `the token answer`() {
        val whole = """{"token":"mss_AbC-_9","session_id":"s1","email":"owner@example.com","device":"Pixel","expires_at":"2027-02-01T00:00:00Z","more":{}}"""
        assertEquals(SignedIn("mss_AbC-_9", "owner@example.com"), SignedIn.fromJson(whole))
        assertEquals(SignedIn("mss_1", null), SignedIn.fromJson("""{"token":"mss_1","email":null}"""))
        for (broken in listOf("", "<html>", "{}", "null", "[]", """{"token":null}""", """{"token":""}""", """{"token":"a b"}""", """{"token":"a\nb"}""", """{"token":{}}""")) {
            assertNull(broken, SignedIn.fromJson(broken))
        }
    }

    @Test
    fun `only printable text is a token`() {
        assertTrue(isToken("mss_0123-abc.~"))
        for (text in listOf("", "a b", "a\r\nX-Evil: 1", "tökén", "a\u0000", "x".repeat(513))) assertFalse(text, isToken(text))
    }

    @Test
    fun `what a home offers`() {
        assertTrue(offersGoogle("""{"version":1,"methods":["google","api_token"]}"""))
        for (config in listOf("""{"version":1,"methods":["api_token"]}""", """{"version":1}""", """{"methods":"google"}""", "", "<html>google</html>")) {
            assertFalse(config, offersGoogle(config))
        }
    }

    @Test
    fun `every error code of the contract has a sentence of its own`() {
        val codes = listOf("cancelled", "not_allowed", "expired", "google_failed", "invalid_code")
        val sentences = codes.map(SignInMessages::forCode)
        assertEquals(codes.size, sentences.toSet().size)
        assertTrue(sentences.none { s -> codes.any { it in s && '_' in it } })
        assertTrue("new_reason" in SignInMessages.forCode("new_reason"))
        assertEquals("Too many attempts. Try again in 45 seconds.", SignInMessages.tooMany(45))
        assertEquals("Too many attempts. Try again in 5 minutes.", SignInMessages.tooMany(241))
        assertEquals(SignInMessages.tooMany(null), SignInMessages.tooMany(-1))
    }
}
