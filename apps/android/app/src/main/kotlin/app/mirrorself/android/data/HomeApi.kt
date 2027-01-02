package app.mirrorself.android.data

import app.mirrorself.android.core.FileNames
import app.mirrorself.android.core.Format
import app.mirrorself.android.core.HomeAddress
import app.mirrorself.android.core.SignInMessages
import app.mirrorself.android.core.bool
import app.mirrorself.android.core.get
import app.mirrorself.android.core.int
import app.mirrorself.android.core.parseJson
import app.mirrorself.android.core.str
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.ConnectException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLException
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import okhttp3.Call
import okhttp3.Callback
import okhttp3.MediaType
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okio.BufferedSink
import okio.source

/** Something to tell the user, in a sentence. */
open class HomeError(message: String, val status: Int? = null, val code: String? = null, val retryAfter: Long? = null) : Exception(message)

/** The token is not accepted any more; the app is on its way to the sign-in screen. */
class SignInRequired : HomeError(SignInMessages.ENDED, 401)

class Answer(val status: Int, val body: String, val retryAfter: Long?) {
    val ok: Boolean get() = status in 200..299

    fun error(): HomeError {
        val json = parseJson(body)
        return HomeError(json["error"].str ?: explain(status), status, json["code"].str, retryAfter)
    }
}

private fun explain(status: Int): String = when (status) {
    in 300..399 -> "The home sent the app to another page, probably a sign-in in front of it that only a browser can pass."
    413 -> "The file is too large to send this way."
    421 -> "The home does not answer to this name. Use the address in its settings."
    429 -> SignInMessages.tooMany(null)
    502, 503, 504, 530 -> "The home is not running, or what stands in front of it cannot reach it ($status)."
    else -> "The home answered with an error ($status)."
}

/**
 * HTTP as every request here needs it: no cache, and no redirects, which could
 * carry the token to another address. A home does not redirect under `/v1`.
 */
class Http(client: OkHttpClient = OkHttpClient()) {
    private val client = client.newBuilder()
        .cache(null)
        .followRedirects(false)
        .followSslRedirects(false)
        .connectTimeout(15, TimeUnit.SECONDS)
        // A home answers one request at a time and may be processing a file.
        .readTimeout(2, TimeUnit.MINUTES)
        .build()
    private val patient = this.client.newBuilder().readTimeout(15, TimeUnit.MINUTES).writeTimeout(2, TimeUnit.MINUTES).build()

    suspend fun answer(request: Request, patient: Boolean = false): Answer = open(request, patient).use { response ->
        reading { Answer(response.code, response.body.string(), response.header("Retry-After")?.trim()?.toLongOrNull()) }
    }

    /** The caller closes the response. */
    suspend fun open(request: Request, patient: Boolean = false): Response = try {
        (if (patient) this.patient else client).newCall(request).await()
    } catch (e: IOException) {
        throw HomeError(explain(e))
    }

    private suspend fun Call.await(): Response = suspendCancellableCoroutine { waiting ->
        waiting.invokeOnCancellation { cancel() }
        enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) = waiting.resumeWithException(e)

            override fun onResponse(call: Call, response: Response) = waiting.resume(response) { _, unused, _ -> unused.close() }
        })
    }

    companion object {
        suspend fun <T> reading(block: () -> T): T = try {
            runInterruptible(Dispatchers.IO) { block() }
        } catch (e: IOException) {
            throw HomeError(explain(e))
        }

        // The library's own messages can hold addresses, so none is passed on.
        private fun explain(e: IOException): String = when (e) {
            is UnknownHostException -> "There is no such address, or this phone is offline."
            is ConnectException -> "Nothing answers at this address. Is the home running?"
            is SocketTimeoutException -> "The home did not answer in time."
            is SSLException -> "No secure connection: the certificate at this address is not one this phone trusts."
            else -> "The connection to the home broke off. Check the network and try again."
        }
    }
}

/** What became of a file that was sent. */
data class Sent(val text: String, val ok: Boolean)

/** An original from the vault, ready to be written where the user wants it. */
class Original(val name: String, val mime: String, private val response: Response) : AutoCloseable {
    suspend fun copyTo(out: OutputStream) = withContext(Dispatchers.IO) {
        response.body.byteStream().use { input ->
            val buffer = ByteArray(64 * 1024)
            while (true) {
                ensureActive()
                val n = input.read(buffer)
                if (n < 0) break
                out.write(buffer, 0, n)
            }
        }
    }

    override fun close() = response.close()
}

/** One home with one token. */
class HomeApi(private val http: Http, val session: Session, private val onRefused: suspend (Session) -> Unit) {
    suspend fun get(path: String, vararg query: Pair<String, String?>): JsonElement {
        val url = session.home.resolve("v1/$path")
        for ((name, value) in query) if (value != null) url.addQueryParameter(name, value)
        return json(Request.Builder().url(url.build()))
    }

    suspend fun post(path: String, body: JsonObject): JsonElement =
        json(Request.Builder().url(session.home.resolve("v1/$path").build()).post(body.toString().toRequestBody(JSON)))

    suspend fun delete(path: String): JsonElement =
        json(Request.Builder().url(session.home.resolve("v1/$path").build()).delete())

    /** Sends one file to be stored and processed. [length] is -1 when unknown. */
    suspend fun upload(name: String, length: Long, file: InputStream): Sent {
        val body = object : RequestBody() {
            override fun contentType(): MediaType = BYTES

            override fun contentLength(): Long = length

            // The stream can be read once, and a file is not sent twice unasked.
            override fun isOneShot(): Boolean = true

            override fun writeTo(sink: BufferedSink) {
                try {
                    file.source().use { sink.writeAll(it) }
                } catch (e: RuntimeException) {
                    // What another app's provider throws must not end this one.
                    throw IOException(e)
                }
            }
        }
        val request = Request.Builder().url(session.home.resolve("v1/upload").build())
            .header("X-File-Name", FileNames.encode(name)).post(body)
        return sent(json(request, patient = true))
    }

    suspend fun original(rawId: String, fallbackName: String?): Original {
        val response = http.open(signed(Request.Builder().url(session.home.resolve("v1/raw/$rawId").build())))
        if (!response.isSuccessful) {
            response.use { check(Answer(it.code, Http.reading { it.body.string() }, null)) }
        }
        return Original(
            name = FileNames.suggested(response.header("Content-Disposition"), fallbackName),
            mime = response.body.contentType()?.let { "${it.type}/${it.subtype}" } ?: "application/octet-stream",
            response = response,
        )
    }

    private fun signed(request: Request.Builder) = request.header("Authorization", "Bearer ${session.token}").build()

    private suspend fun json(request: Request.Builder, patient: Boolean = false): JsonElement {
        val answer = http.answer(signed(request), patient)
        check(answer)
        return parseJson(answer.body) ?: throw HomeError("This address did not answer like a MirrorSelf home.")
    }

    private suspend fun check(answer: Answer) {
        if (answer.status == 401) {
            onRefused(session)
            throw SignInRequired()
        }
        if (!answer.ok) throw answer.error()
    }

    companion object {
        val JSON = "application/json".toMediaType()
        private val BYTES = "application/octet-stream".toMediaType()

        /** The sentence the web console shows for an upload. */
        fun sent(answer: JsonElement): Sent {
            val parts = mutableListOf(if (answer["created"].bool) "stored" else "already here")
            val seen = answer["recognition"]
            if (seen["recognised"].bool) {
                val imaging = seen["as"].str == "imaging_study"
                parts += if (imaging) "an imaging study" else "a checkup report with ${Format.count(seen["results"].int ?: 0, "value")}"
                val waiting = seen["pending_review"].int ?: 0
                if (!imaging && waiting > 0) parts += "$waiting more to review"
            }
            val problem = answer["errors"][0]
            val why = problem?.let { "; processing reported: ${it["error"].str ?: it["status"].str ?: "an error"}" }.orEmpty()
            return Sent(parts.joinToString(", ") + why, ok = problem == null)
        }
    }
}
