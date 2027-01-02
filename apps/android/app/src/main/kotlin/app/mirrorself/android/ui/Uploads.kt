package app.mirrorself.android.ui

import android.content.ContentResolver
import android.content.Context
import android.content.res.AssetFileDescriptor
import android.database.Cursor
import android.net.Uri
import android.provider.OpenableColumns
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.mirrorself.android.data.HomeApi
import app.mirrorself.android.data.HomeError
import app.mirrorself.android.data.Sent
import app.mirrorself.android.data.SignInRequired
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A file another app, or a picker, lets this app read. */
class PickedFile(val uri: Uri, val name: String, val size: Long)

/**
 * Looks at what was picked or shared. Only `content:` addresses of other apps
 * count: with any other, an app could have this one send its own files.
 */
fun pickedFiles(context: Context, uris: List<Uri>): List<PickedFile> = uris.distinct()
    .filter { it.scheme == ContentResolver.SCHEME_CONTENT && it.authority?.substringAfter('@')?.startsWith(context.packageName) == false }
    .map { uri ->
        var name: String? = null
        var size = -1L
        try {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { row ->
                if (row.moveToFirst()) {
                    name = row.column(OpenableColumns.DISPLAY_NAME) { getString(it) }
                    size = row.column(OpenableColumns.SIZE) { getLong(it) } ?: -1
                }
            }
        } catch (_: RuntimeException) {
            // Another app's provider may fail in any way; the file may still open.
        }
        PickedFile(uri, name?.takeIf { it.isNotBlank() } ?: uri.lastPathSegment?.substringAfterLast('/') ?: "file", size)
    }

private fun <T> Cursor.column(name: String, read: Cursor.(Int) -> T): T? =
    getColumnIndex(name).takeIf { it >= 0 && !isNull(it) }?.let { read(it) }

/** What became of one file since the app was opened. */
class Upload(val name: String) {
    var text by mutableStateOf("sending…")
    var ok by mutableStateOf<Boolean?>(null)
}

/** Sends files one after the other, as the home would process them anyway. */
class Uploads(private val scope: CoroutineScope, private val api: HomeApi, private val onDone: () -> Unit) {
    /** Newest first. */
    val sent = mutableStateListOf<Upload>()
    var busy by mutableStateOf(false)
        private set

    fun send(context: Context, files: List<PickedFile>) {
        if (busy || files.isEmpty()) return
        busy = true
        val resolver = context.applicationContext.contentResolver
        val queue = files.map { it to Upload(it.name).apply { text = "waiting…" } }
        sent.addAll(0, queue.map { it.second }.reversed())
        scope.launch {
            try {
                for ((file, upload) in queue) {
                    upload.text = "sending…"
                    val result = send(resolver, file)
                    upload.text = result.text
                    upload.ok = result.ok
                }
            } catch (_: SignInRequired) {
                return@launch
            } finally {
                busy = false
            }
            onDone()
        }
    }

    private suspend fun send(resolver: ContentResolver, file: PickedFile): Sent {
        val opened = withContext(Dispatchers.IO) { open(resolver, file.uri) } ?: return Sent("this file could not be read", ok = false)
        return try {
            // The length is -1 where only the end of the file will tell.
            opened.use { api.upload(file.name, it.length, it.createInputStream()) }
        } catch (e: SignInRequired) {
            throw e
        } catch (e: HomeError) {
            Sent(e.message.orEmpty(), ok = false)
        } catch (_: IOException) {
            Sent("this file could not be read", ok = false)
        }
    }

    private fun open(resolver: ContentResolver, uri: Uri): AssetFileDescriptor? = try {
        resolver.openAssetFileDescriptor(uri, "r")
    } catch (_: IOException) {
        null
    } catch (_: RuntimeException) {
        // Another app's provider may fail in any way.
        null
    }
}
