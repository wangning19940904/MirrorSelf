package app.mirrorself.android.core

import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64

/** The secrets of one sign-in attempt (RFC 7636) and the home's shape for them. */
object Pkce {
    private val random = SecureRandom()

    /** 43 characters that are never sent before the code comes back. */
    fun newVerifier(): String = randomText()

    /** 43 characters that come back unchanged and tie the answer to this attempt. */
    fun newState(): String = randomText()

    fun challenge(verifier: String): String =
        encode(MessageDigest.getInstance("SHA-256").digest(verifier.toByteArray(Charsets.US_ASCII)))

    fun sameText(a: String, b: String): Boolean =
        MessageDigest.isEqual(a.toByteArray(Charsets.UTF_8), b.toByteArray(Charsets.UTF_8))

    private fun randomText(): String = encode(ByteArray(32).also(random::nextBytes))

    private fun encode(bytes: ByteArray): String = Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)
}
