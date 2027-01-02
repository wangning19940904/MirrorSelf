package app.mirrorself.android.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.mirrorself.android.core.get
import app.mirrorself.android.core.items
import app.mirrorself.android.core.num
import app.mirrorself.android.core.str
import app.mirrorself.android.core.strings
import kotlinx.serialization.json.JsonElement

@Composable
fun FilesScreen(home: HomeModel, actions: Actions) {
    LoadedPage(home.files, "Documents, notes and photos, with what was read from each file.") { d ->
        item { AddFiles(home.uploads) }
        val files = d["items"].items
        if (files.isEmpty()) item { Empty("No files yet.") }
        items(files, key = { it["id"].str.orEmpty() }) { FileEntry(it, actions) }
        item { Notes(d["notes"].strings) }
    }
}

@Composable
private fun AddFiles(uploads: Uploads) {
    val context = LocalContext.current
    val photos = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia()) { uploads.send(context, pickedFiles(context, it)) }
    val documents = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uploads.send(context, pickedFiles(context, it)) }
    Panel(title = "Add files") {
        Muted("Photos, PDFs, bills and Health exports. They are sent to your home as soon as you have picked them.")
        Muted("Android takes the place and the file name out of photos added with “Add photos”. “Add files” sends every file exactly as it is.", Modifier.padding(top = 4.dp))
        FlowRow(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { photos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }, enabled = !uploads.busy) { Text("Add photos") }
            OutlinedButton(onClick = { documents.launch(arrayOf("*/*")) }, enabled = !uploads.busy) { Text("Add files") }
        }
        SentFiles(uploads.sent)
    }
}

/** What became of each file, newest first. */
@Composable
fun SentFiles(sent: List<Upload>) {
    if (sent.isEmpty()) return
    Column(Modifier.padding(top = 8.dp).semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        for (upload in sent) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                if (upload.ok == null) CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
                Text(
                    "${upload.name}: ${upload.text}", style = MaterialTheme.typography.bodyMedium,
                    color = if (upload.ok == false) LocalPalette.current.bad else MaterialTheme.colorScheme.onSurface,
                )
            }
        }
    }
}

@Composable
private fun FileEntry(file: JsonElement, actions: Actions) {
    val format = LocalFormat.current
    Panel {
        PanelTitle(file["title"].str ?: file["file_name"].str ?: file["id"].str.orEmpty())
        FlowRow(Modifier.padding(vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Pill(listOfNotNull(file["type"].str, file["subtype"].str).joinToString(" / "))
            val status = file["status"].str.orEmpty()
            Pill("$status · ${file["method"].str.orEmpty()}", if (status == "needs_review") Tone.Warn else Tone.Plain)
        }
        val taken = file["local_date"].str
        val place = file["place"].str?.let { " ($it)" }.orEmpty()
        Muted(
            listOfNotNull(
                file["file_name"].str,
                if (taken != null) "taken ${format.date(taken)} ${format.timeOn(taken, file["event_start"].str)}".trim() else "received ${format.stamp(file["received_at"].str)}",
                file["lat"].num?.let { "at ${format.number(it, 4)}, ${format.number(file["lon"].num, 4)}$place" },
            ).joinToString(" · "),
        )
        file["text"].str?.takeIf { it.isNotEmpty() }?.let { text ->
            Muted(if (file["text_source"].str == "ocr") "Text read from the image" else "Text from the file", Modifier.padding(top = 8.dp))
            FileText(text)
        }
        (file["raw_id"].str ?: file["citations"].items.firstNotNullOfOrNull { it["raw_id"].str })?.let { raw ->
            OriginalButton { actions.original(raw, file["file_name"].str) }
        }
    }
}

/** Text of a file is shown as it is: no links, no formatting. */
@Composable
private fun FileText(text: String) {
    var whole by remember { mutableStateOf(false) }
    var cut by remember { mutableStateOf(false) }
    Text(
        text, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace,
        maxLines = if (whole) Int.MAX_VALUE else 8, overflow = TextOverflow.Ellipsis,
        onTextLayout = { if (!whole) cut = it.hasVisualOverflow },
        modifier = Modifier.padding(top = 4.dp).fillMaxWidth().background(MaterialTheme.colorScheme.background, MaterialTheme.shapes.small).padding(12.dp),
    )
    if (cut || whole) InlineButton(if (whole) "Show less" else "Show all") { whole = !whole }
}
