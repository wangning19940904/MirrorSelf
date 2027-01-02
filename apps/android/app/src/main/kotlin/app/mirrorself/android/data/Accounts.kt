package app.mirrorself.android.data

import app.mirrorself.android.core.HomeAddress
import app.mirrorself.android.core.PendingSignIn
import app.mirrorself.android.core.Pkce
import app.mirrorself.android.core.SignInMessages
import app.mirrorself.android.core.SignInReturn
import app.mirrorself.android.core.SignedIn
import app.mirrorself.android.core.bool
import app.mirrorself.android.core.get
import app.mirrorself.android.core.isToken
import app.mirrorself.android.core.offersGoogle
import app.mirrorself.android.core.parseJson
import app.mirrorself.android.core.str
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

/** A home this device is signed in to. */
data class Session(val home: HomeAddress, val token: String, val google: Boolean, val email: String?) {
    // The token stays out of anything that prints this.
    override fun toString(): String = "Session($home)"
}

sealed interface SignIn {
    data object Starting : SignIn

    /** [address] is the home used last; [message] says why this screen shows. */
    data class Out(val address: String = "", val message: String? = null) : SignIn

    data class In(val session: Session) : SignIn
}

/** Who is signed in where. The only place that keeps, reads and forgets a token. */
class Accounts(
    private val files: SealedFiles,
    private val http: Http,
    private val now: () -> Long = System::currentTimeMillis,
    private val emulatorHost: Boolean = false,
    private val disk: CoroutineDispatcher = Dispatchers.IO,
) {
    private val lock = Mutex()
    private val _state = MutableStateFlow<SignIn>(SignIn.Starting)
    val state: StateFlow<SignIn> = _state.asStateFlow()

    /** True while a code from the browser is exchanged. */
    private val _finishing = MutableStateFlow(false)
    val finishing: StateFlow<Boolean> = _finishing.asStateFlow()

    /** Also in memory, for a device whose key store does not work. */
    private var pending: PendingSignIn? = null

    suspend fun load() = lock.withLock { loadLocked() }

    private suspend fun loadLocked() {
        if (_state.value != SignIn.Starting) return
        val saved = withContext(disk) { files.read(ACCOUNT) }?.let(::parseJson)
        val home = saved["home"].str?.let { address(it) }
        val token = saved["token"].str?.takeIf(::isToken)
        _state.value = if (home != null && token != null) {
            SignIn.In(Session(home, token, saved["google"].bool, saved["email"].str))
        } else {
            SignIn.Out(home?.toString().orEmpty())
        }
    }

    fun parse(typed: String): HomeAddress.Parsed = HomeAddress.parse(typed, emulatorHost)

    private fun address(text: String) = (parse(text) as? HomeAddress.Parsed.Ok)?.address

    /** Whether a home answers at [home], and whether it offers Google. */
    suspend fun offersGoogle(home: HomeAddress): Boolean {
        val health = http.answer(request(home, "v1/health"))
        if (!health.ok && parseJson(health.body) == null && health.status != 404) throw health.error()
        if (!health.ok || !parseJson(health.body)["ok"].bool) throw HomeError("There is no MirrorSelf home at this address.")
        val config = http.answer(request(home, "v1/auth/config"))
        return when {
            config.ok -> offersGoogle(config.body)
            // A home from before Google sign-in.
            config.status == 401 || config.status == 404 -> false
            else -> throw config.error()
        }
    }

    /** Starts a new attempt, ending any other, and returns the page to open in the browser. */
    suspend fun startGoogle(home: HomeAddress, device: String): String = lock.withLock {
        val attempt = PendingSignIn.start(home, now())
        pending = attempt
        withContext(disk) { files.write(PENDING, attempt.toJson()) }
        // The address is there again if the browser never comes back.
        out(null, home)
        home.resolve("auth/google/start")
            .addQueryParameter("client", "android")
            .addQueryParameter("challenge", Pkce.challenge(attempt.verifier))
            .addQueryParameter("state", attempt.state)
            .addQueryParameter("device", deviceName(device))
            .build().toString()
    }

    /** Takes the address the browser came back with. Works in a process that was just started for it. */
    suspend fun finishGoogle(returned: String?) = lock.withLock {
        loadLocked()
        if (_state.value is SignIn.In) return@withLock
        val answer = SignInReturn.parse(returned)
        val attempt = pending ?: withContext(disk) { files.read(PENDING) }?.let(PendingSignIn::fromJson)
        val state = when (answer) {
            is SignInReturn.Code -> answer.state
            is SignInReturn.Failed -> answer.state
            SignInReturn.Malformed -> null
        }
        // Any app can send this address. One that does not know the state
        // neither signs anybody in nor ends the attempt that is under way.
        if (attempt == null || state == null || !Pkce.sameText(state, attempt.state)) {
            out(SignInMessages.NOT_OURS)
            return@withLock
        }
        forgetPending()
        when {
            attempt.expired(now()) -> out(SignInMessages.TOO_LATE, attempt.home)
            answer is SignInReturn.Failed -> out(SignInMessages.forCode(answer.error), attempt.home)
            answer is SignInReturn.Code -> {
                _finishing.value = true
                try {
                    enter(exchange(attempt, answer.code))
                } catch (e: HomeError) {
                    out(e.message, attempt.home)
                } finally {
                    _finishing.value = false
                }
            }
        }
    }

    private suspend fun exchange(attempt: PendingSignIn, code: String): Session {
        val body = buildJsonObject {
            put("code", code)
            put("verifier", attempt.verifier)
        }.toString().toRequestBody(HomeApi.JSON)
        val answer = http.answer(Request.Builder().url(attempt.home.resolve("v1/auth/token").build()).post(body).build())
        if (answer.status == 429) throw HomeError(SignInMessages.tooMany(answer.retryAfter))
        if (!answer.ok) {
            val error = answer.error()
            throw if (error.code != null) HomeError(SignInMessages.forCode(error.code)) else error
        }
        val given = SignedIn.fromJson(answer.body) ?: throw HomeError("This address did not answer like a MirrorSelf home.")
        return Session(attempt.home, given.token, google = true, email = given.email)
    }

    /** Signs in with the home's API token after trying it. */
    suspend fun useToken(home: HomeAddress, typed: String) = lock.withLock {
        val token = typed.trim()
        if (!isToken(token)) throw HomeError("This is not an API token. It is one line of letters and digits.")
        val answer = http.answer(Request.Builder().url(home.resolve("v1/overview").build()).header("Authorization", "Bearer $token").build())
        when {
            answer.status == 401 -> throw HomeError("That token was not accepted.")
            answer.status == 403 -> throw HomeError("That credential can only upload files. Use the API token.")
            answer.status == 429 -> throw HomeError(SignInMessages.tooMany(answer.retryAfter))
            !answer.ok -> throw answer.error()
            parseJson(answer.body) == null -> throw HomeError("This address did not answer like a MirrorSelf home.")
        }
        forgetPending()
        enter(Session(home, token, google = false, email = null))
    }

    /** The home refused the token of [session]; a newer one is left alone. */
    suspend fun refused(session: Session) = lock.withLock {
        if ((_state.value as? SignIn.In)?.session != session) return@withLock
        out(if (session.google) SignInMessages.ENDED else SignInMessages.TOKEN_REFUSED, session.home)
    }

    /** Ends the session at the home where it can, and forgets the token either way. */
    suspend fun signOut() {
        val session = (_state.value as? SignIn.In)?.session ?: return
        val reached = !session.google || try {
            val request = Request.Builder().url(session.home.resolve("v1/auth/sign-out").build())
                .header("Authorization", "Bearer ${session.token}").post("".toRequestBody())
            http.answer(request.build()).let { it.ok || it.status == 401 }
        } catch (_: HomeError) {
            false
        }
        lock.withLock {
            if ((_state.value as? SignIn.In)?.session != session) return@withLock
            val message = "Signed out on this phone, but the home could not be told. End this session from another device, or it ends after 30 days without use."
            out(if (reached) null else message, session.home)
        }
    }

    private suspend fun enter(session: Session) {
        _state.value = SignIn.In(session)
        val saved = buildJsonObject {
            put("home", session.home.toString())
            put("token", session.token)
            put("google", session.google)
            put("email", session.email)
        }.toString()
        withContext(disk) { files.write(ACCOUNT, saved) }
    }

    private suspend fun out(message: String?, home: HomeAddress? = null) {
        val address = home?.toString() ?: (_state.value as? SignIn.Out)?.address.orEmpty()
        // The token is gone from the disk before the screen says so.
        withContext(disk) {
            files.delete(ACCOUNT)
            if (address.isNotEmpty()) files.write(ACCOUNT, buildJsonObject { put("home", address) }.toString())
        }
        _state.value = SignIn.Out(address, message)
    }

    private suspend fun forgetPending() {
        pending = null
        withContext(disk) { files.delete(PENDING) }
    }

    private fun request(home: HomeAddress, path: String) = Request.Builder().url(home.resolve(path).build()).build()

    companion object {
        private const val ACCOUNT = "account"
        private const val PENDING = "pending-sign-in"

        /** What the list of sessions calls this device: at most 64 characters, all printable. */
        fun deviceName(name: String): String =
            name.filterNot { it.isISOControl() || it.isSurrogate() }.trim().take(64).trim().ifEmpty { "Android" }
    }
}
