package app.mirrorself.android.core

import java.net.URI
import java.net.URISyntaxException
import java.net.URLDecoder
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** One sign-in that left for the browser and has not come back. */
data class PendingSignIn(val home: HomeAddress, val verifier: String, val state: String, val startedAt: Long) {
    // The verifier stays out of anything that prints this.
    override fun toString(): String = "PendingSignIn($home)"

    fun expired(now: Long): Boolean = now - startedAt !in 0..LIFETIME_MS

    fun toJson(): String = buildJsonObject {
        put("home", home.toString())
        put("verifier", verifier)
        put("state", state)
        put("started_at", startedAt)
    }.toString()

    companion object {
        /** Long enough to find a password; the home decides for itself as well. */
        const val LIFETIME_MS = 30 * 60 * 1000L

        fun start(home: HomeAddress, now: Long) = PendingSignIn(home, Pkce.newVerifier(), Pkce.newState(), now)

        fun fromJson(text: String): PendingSignIn? {
            val json = parseJson(text)
            val home = HomeAddress.parse(json["home"].str.orEmpty(), emulatorHost = true) as? HomeAddress.Parsed.Ok ?: return null
            return PendingSignIn(
                home = home.address,
                verifier = json["verifier"].str ?: return null,
                state = json["state"].str ?: return null,
                startedAt = json["started_at"].str?.toLongOrNull() ?: return null,
            )
        }
    }
}

/** What the browser brought back. */
sealed interface SignInReturn {
    /** Anything that is not exactly an answer of the home. */
    data object Malformed : SignInReturn

    data class Code(val code: String, val state: String) : SignInReturn {
        override fun toString(): String = "Code"
    }

    data class Failed(val error: String, val state: String) : SignInReturn

    companion object {
        private const val SCHEME = "app.mirrorself"
        private const val PATH = "/signed-in"
        private const val MAX_LENGTH = 4096
        private val STATE = Regex("[A-Za-z0-9_-]{16,128}")
        private val CODE = Regex("[\\x21-\\x7e]{1,1024}")
        private val ERROR = Regex("[a-z0-9_]{1,64}")

        fun parse(address: String?): SignInReturn {
            if (address == null || address.length > MAX_LENGTH) return Malformed
            val uri = try {
                URI(address)
            } catch (_: URISyntaxException) {
                return Malformed
            }
            if (!SCHEME.equals(uri.scheme, ignoreCase = true) || uri.rawAuthority != null || uri.rawPath != PATH) return Malformed
            val query = parameters(uri.rawQuery ?: return Malformed) ?: return Malformed
            val state = query["state"]?.takeIf(STATE::matches) ?: return Malformed
            val code = query["code"]
            val error = query["error"]
            return when {
                code != null && error == null && CODE.matches(code) -> Code(code, state)
                error != null && code == null && ERROR.matches(error) -> Failed(error, state)
                else -> Malformed
            }
        }

        /** Null if a name comes twice or an escape is broken. */
        private fun parameters(query: String): Map<String, String>? {
            val out = mutableMapOf<String, String>()
            for (pair in query.split('&')) {
                val (name, value) = try {
                    URLDecoder.decode(pair.substringBefore('='), "UTF-8") to URLDecoder.decode(pair.substringAfter('=', ""), "UTF-8")
                } catch (_: IllegalArgumentException) {
                    return null
                }
                if (out.put(name, value) != null) return null
            }
            return out
        }
    }
}

/** What `POST /v1/auth/token` gives for a code. */
data class SignedIn(val token: String, val email: String?) {
    override fun toString(): String = "SignedIn"

    companion object {
        fun fromJson(text: String): SignedIn? {
            val json = parseJson(text)
            val token = json["token"].str?.takeIf(::isToken) ?: return null
            return SignedIn(token, json["email"].str)
        }
    }
}

/** A token goes into a header: printable, and no spaces. */
fun isToken(text: String): Boolean = text.length in 1..512 && text.all { it in '\u0021'..'\u007e' }

/** Whether `GET /v1/auth/config` offers Google. */
fun offersGoogle(text: String): Boolean = "google" in parseJson(text)["methods"].strings

/** The sentences for what can go wrong between the browser and the home. */
object SignInMessages {
    const val NOT_OURS = "The browser came back with a sign-in this app did not start. Nothing was changed; try again."
    const val TOO_LATE = "That sign-in took too long. Try again."
    const val ENDED = "Your sign-in has ended. Sign in again."
    const val TOKEN_REFUSED = "The token was not accepted. Sign in again."

    fun forCode(code: String?): String = when (code) {
        "cancelled" -> "Sign-in was cancelled."
        "not_allowed" -> "This Google account may not open this home. Its owner decides who may, in the home’s settings."
        "expired" -> TOO_LATE
        "google_failed" -> "Google could not complete the sign-in. Try again."
        "invalid_code" -> "That sign-in is no longer valid. Try again."
        else -> "The sign-in did not work${code?.let { " ($it)" }.orEmpty()}. Try again."
    }

    fun tooMany(retryAfterSeconds: Long?): String = when {
        retryAfterSeconds == null || retryAfterSeconds <= 0 -> "Too many attempts. Wait a minute, then try again."
        retryAfterSeconds < 120 -> "Too many attempts. Try again in $retryAfterSeconds seconds."
        else -> "Too many attempts. Try again in ${(retryAfterSeconds + 59) / 60} minutes."
    }
}
