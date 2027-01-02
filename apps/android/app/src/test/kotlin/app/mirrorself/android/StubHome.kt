package app.mirrorself.android

import app.mirrorself.android.core.HomeAddress
import app.mirrorself.android.core.Pkce
import app.mirrorself.android.core.get
import app.mirrorself.android.core.parseJson
import app.mirrorself.android.core.str
import app.mirrorself.android.data.Sealer
import java.security.GeneralSecurityException
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import okhttp3.HttpUrl.Companion.toHttpUrl

/**
 * The auth endpoints of `docs/apps-plan.md`, with the checks a home makes:
 * a code works once, and only with the verifier of its challenge.
 */
class StubHome(private val google: Boolean = true) : Dispatcher(), AutoCloseable {
    private val server = MockWebServer()
    private val challenges = mutableMapOf<String, String>()
    val tokens = mutableSetOf(API_TOKEN)
    var override: ((RecordedRequest) -> MockResponse?) = { null }
    val requests = mutableListOf<RecordedRequest>()
    val address: HomeAddress

    init {
        server.dispatcher = this
        server.start()
        address = (HomeAddress.parse("http://127.0.0.1:${server.port}") as HomeAddress.Parsed.Ok).address
    }

    /** What the browser would bring back after Google said yes. */
    fun approve(startPage: String): String {
        val url = startPage.toHttpUrl()
        val code = "code-${challenges.size}"
        challenges[code] = url.queryParameter("challenge")!!
        return "app.mirrorself:/signed-in?code=$code&state=${url.queryParameter("state")}"
    }

    override fun dispatch(request: RecordedRequest): MockResponse {
        synchronized(requests) { requests += request }
        override(request)?.let { return it }
        val token = request.headers["Authorization"]?.removePrefix("Bearer ")
        val path = request.url.encodedPath
        return when {
            path == "/v1/health" -> json(200, """{"ok":true}""")
            path == "/v1/auth/config" -> if (google) json(200, """{"version":1,"methods":["google","api_token"]}""") else json(404, "")
            path == "/v1/auth/token" -> exchange(request.body!!.utf8())
            token !in tokens -> json(401, """{"error":"sign in","code":"sign_in_required"}""")
            path == "/v1/auth/sign-out" -> json(200, """{"ended":true}""").also { tokens -= token!! }
            path == "/v1/overview" -> json(200, """{"raw_objects":{"count":1}}""")
            path == "/v1/upload" -> json(200, """{"created":true,"recognition":{"recognised":true,"as":"checkup_report","results":11,"pending_review":2},"errors":[]}""")
            else -> json(404, """{"error":"there is no such thing"}""")
        }
    }

    private fun exchange(body: String): MockResponse {
        val sent = parseJson(body)
        val challenge = challenges.remove(sent["code"].str)
        if (challenge == null || challenge != Pkce.challenge(sent["verifier"].str.orEmpty())) return json(400, """{"error":"no such code","code":"invalid_code"}""")
        val token = "mss_${tokens.size}"
        tokens += token
        return json(200, """{"token":"$token","session_id":"s","email":"owner@example.com","device":"Test","expires_at":"2027-02-01T00:00:00Z"}""")
    }

    override fun close() = server.close()

    companion object {
        const val API_TOKEN = "api-token-for-tests"

        fun json(status: Int, body: String, vararg headers: Pair<String, String>): MockResponse =
            MockResponse.Builder().code(status).body(body).apply { headers.forEach { (k, v) -> addHeader(k, v) } }.build()
    }
}

/** Stands in for the Android Keystore: not secret, but it notices a swapped or changed file. */
class TestSealer(var broken: Boolean = false) : Sealer {
    override fun seal(plain: ByteArray, name: String): ByteArray {
        if (broken) throw GeneralSecurityException("no key store")
        return "$name|".encodeToByteArray() + plain.map { (it.toInt() xor 0x5a).toByte() }
    }

    override fun open(sealed: ByteArray, name: String): ByteArray {
        val head = "$name|".encodeToByteArray()
        if (broken || sealed.size < head.size || !sealed.copyOf(head.size).contentEquals(head)) throw GeneralSecurityException("not ours")
        return sealed.drop(head.size).map { (it.toInt() xor 0x5a).toByte() }.toByteArray()
    }
}
