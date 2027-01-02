package app.mirrorself.android.core

import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/** Where a home is served: a scheme, a host and a port, and nothing else. */
@JvmInline
value class HomeAddress private constructor(private val url: HttpUrl) {
    /** `https://home.example.com`, with the port only where it is not the usual one. */
    override fun toString(): String = url.toString().removeSuffix("/")

    val host: String get() = url.host

    fun resolve(path: String): HttpUrl.Builder {
        val builder = url.newBuilder().encodedPath("/")
        path.trim('/').split('/').forEach { builder.addPathSegment(it) }
        return builder
    }

    sealed interface Parsed {
        data class Ok(val address: HomeAddress) : Parsed

        data class Refused(val why: String) : Parsed
    }

    companion object {
        private val LOOPBACK = setOf("localhost", "127.0.0.1", "::1")
        private const val EMULATOR_HOST = "10.0.2.2"
        private val SCHEME = Regex("^([A-Za-z][A-Za-z0-9+.-]*):(?=//)")

        /**
         * Reads what somebody typed or pasted. Plain HTTP is accepted for this
         * device alone, since everything a home answers is private;
         * [emulatorHost] adds the emulator's name for its computer.
         */
        fun parse(typed: String, emulatorHost: Boolean = false): Parsed {
            val text = typed.trim()
            if (text.isEmpty()) return Parsed.Refused("Enter your home’s address.")
            val plainHosts = if (emulatorHost) LOOPBACK + EMULATOR_HOST else LOOPBACK
            val scheme = SCHEME.find(text)?.groupValues?.get(1)?.lowercase()
            val url = when (scheme) {
                "https", "http" -> text.toHttpUrlOrNull()
                null -> {
                    // "home.example.com" means HTTPS; "127.0.0.1:12500" can only be plain.
                    val guess = "https://$text".toHttpUrlOrNull()
                    if (guess != null && guess.host in plainHosts) "http://$text".toHttpUrlOrNull() else guess
                }
                else -> return Parsed.Refused("The address has to start with https://.")
            } ?: return Parsed.Refused("This is not an address. It looks like https://home.example.com.")

            if (url.username.isNotEmpty() || url.password.isNotEmpty()) {
                return Parsed.Refused("Leave the user name and password out of the address.")
            }
            // A fragment is what the web console adds while it is open.
            if (url.encodedPath != "/" || url.query != null) {
                return Parsed.Refused("Enter only the start of the address, like https://${url.host}.")
            }
            if (!url.isHttps && url.host !in plainHosts) {
                return Parsed.Refused("The address has to start with https://. Plain http:// would show your data to the network.")
            }
            return Parsed.Ok(HomeAddress(url.newBuilder().fragment(null).build()))
        }
    }
}
