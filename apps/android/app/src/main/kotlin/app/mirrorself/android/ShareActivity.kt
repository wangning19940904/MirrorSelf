package app.mirrorself.android

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.text.format.Formatter
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.content.IntentCompat
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import app.mirrorself.android.core.Format
import app.mirrorself.android.data.HomeApi
import app.mirrorself.android.data.Session
import app.mirrorself.android.data.SignIn
import app.mirrorself.android.ui.Muted
import app.mirrorself.android.ui.PickedFile
import app.mirrorself.android.ui.SentFiles
import app.mirrorself.android.ui.Uploads
import app.mirrorself.android.ui.MirrorSelfTheme
import app.mirrorself.android.ui.pickedFiles

/**
 * Files that another app shares. Nothing is read or sent before *Add* is
 * tapped; the files stay readable only as long as this screen is open.
 */
class ShareActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        hideFromRecents()
        val files = pickedFiles(this, shared(intent))
        setContent { MirrorSelfTheme { Share(files, onClose = ::finish) } }
    }

    private fun shared(intent: Intent): List<Uri> = when (intent.action) {
        Intent.ACTION_SEND -> listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
        Intent.ACTION_SEND_MULTIPLE -> IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty().filterNotNull()
        else -> emptyList()
    }
}

/** Keeps an upload going while the phone is turned. */
class ShareModel : ViewModel() {
    private var uploads: Uploads? = null

    fun uploads(app: MirrorSelfApp, session: Session): Uploads =
        uploads ?: Uploads(viewModelScope, HomeApi(app.http, session, app.accounts::refused)) {}.also { uploads = it }
}

@Composable
private fun Share(files: List<PickedFile>, onClose: () -> Unit, model: ShareModel = viewModel()) {
    val context = LocalContext.current
    val app = context.mirrorSelf
    val state by app.accounts.state.collectAsStateWithLifecycle()
    Surface(color = MaterialTheme.colorScheme.background, modifier = Modifier.fillMaxSize()) {
        Column(
            Modifier.safeDrawingPadding().verticalScroll(rememberScrollState()).padding(24.dp).widthIn(max = 560.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(14.dp),
            horizontalAlignment = Alignment.Start,
        ) {
            when (val s = state) {
                SignIn.Starting -> Unit
                is SignIn.Out -> {
                    Title("Sign in first")
                    Text("MirrorSelf is not signed in to a home. Sign in, then share the files again.")
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(onClick = {
                            context.startActivity(Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                            onClose()
                        }) { Text("Open MirrorSelf") }
                        OutlinedButton(onClick = onClose) { Text("Cancel") }
                    }
                }
                is SignIn.In -> {
                    val uploads = model.uploads(app, s.session)
                    when {
                        files.isEmpty() -> {
                            Title("Nothing to add")
                            Text("MirrorSelf takes files. What was shared holds none that it can read.")
                            Button(onClick = onClose) { Text("Close") }
                        }
                        uploads.sent.isEmpty() -> {
                            Title("Add ${Format.count(files.size, "file")} to your home?")
                            for (file in files) {
                                Column {
                                    Text(file.name, style = MaterialTheme.typography.bodyLarge)
                                    if (file.size >= 0) Muted(Formatter.formatShortFileSize(context, file.size))
                                }
                            }
                            Muted("Sent to ${s.session.home}, and stored in its vault.")
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Button(onClick = { uploads.send(context, files) }) { Text("Add") }
                                OutlinedButton(onClick = onClose) { Text("Cancel") }
                            }
                        }
                        else -> {
                            Title(if (uploads.busy) "Adding…" else "Done")
                            SentFiles(uploads.sent)
                            if (uploads.busy) Muted("Keep this screen open until every file is sent.")
                            OutlinedButton(onClick = onClose) { Text(if (uploads.busy) "Stop" else "Close") }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Title(text: String) {
    Text(text, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
}
