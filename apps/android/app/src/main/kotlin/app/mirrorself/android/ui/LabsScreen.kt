package app.mirrorself.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import app.mirrorself.android.core.Format
import app.mirrorself.android.core.bool
import app.mirrorself.android.core.get
import app.mirrorself.android.core.int
import app.mirrorself.android.core.items
import app.mirrorself.android.core.str
import app.mirrorself.android.core.strings
import kotlinx.serialization.json.JsonElement

private val DOCUMENT_LABEL = mapOf("checkup_report" to "Checkup report", "imaging_study" to "Imaging study")

@Composable
fun LabsScreen(labs: Loaded<LabsPage>, actions: Actions) {
    val format = LocalFormat.current
    LoadedPage(labs, labs.value?.let(::labsSubtitle)) { page ->
        item { Notes(page.labs["notes"].strings) }
        item {
            CardGrid(page.documents, minWidth = 320.dp) { document, modifier -> Report(document, actions, modifier) }
        }
        item {
            Column(Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                PanelTitle("Across reports")
                Muted("Each value with its own report’s reference range and flag, as printed. Ranges differ between labs and years.")
            }
        }
        // The comparison names its records; panel and printed name are on the record.
        val records = page.labs["results"].items.associateBy { it["id"].str }
        item {
            CardGrid(page.comparison["analytes"].items, minWidth = 320.dp) { analyte, modifier -> Analyte(analyte, records, format, modifier) }
        }
    }
}

private fun labsSubtitle(page: LabsPage): String {
    val imaging = page.documents.count { it["doc_type"].str == "imaging_study" }
    val waiting = page.labs["pending_review"].int ?: 0
    return buildString {
        append("${Format.count(page.labs["count"].int ?: 0, "value")} from ${Format.count(page.documents.size - imaging, "checkup report")}")
        if (imaging > 0) append(" and ${Format.count(imaging, "imaging study", "imaging studies")}")
        if (waiting > 0) append(", plus $waiting waiting for review")
        append('.')
    }
}

@Composable
private fun Report(document: JsonElement, actions: Actions, modifier: Modifier) {
    val format = LocalFormat.current
    val details = document["details"]
    val study = details["study"]
    val blank = details["rows_without_value"].items.size
    Panel(modifier = modifier) {
        PanelTitle(format.date(document["issued_at"].str))
        Text(document["provider"].str ?: "–", style = MaterialTheme.typography.bodyMedium)
        val type = document["doc_type"].str
        Muted(
            listOfNotNull(
                DOCUMENT_LABEL[type] ?: Format.label(type.orEmpty()), document["language"].str,
                document["pages"].int?.let { Format.count(it, "page") }, Format.count(document["results"].int ?: 0, "value"),
            ).joinToString(" · "),
        )
        val recognised = listOf(
            listOfNotNull(study["facility"].str, study["device_maker"].str, study["device_model"].str, study["time"].str).joinToString(" · "),
            details["panels"].strings.joinToString(" · "),
            if (blank > 0) "${Format.count(blank, "row")} listed without a value" else "",
            if (details["recognised_by"].str == "content") "Uploaded as a file, recognised by its content" else "",
        )
        for (text in recognised) if (text.isNotEmpty()) Muted(text, Modifier.padding(top = 4.dp))
        FlowRow(itemVerticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(20.dp)) {
            document["raw_id"].str?.let { raw -> OriginalButton { actions.original(raw, document["title"].str) } }
            val waiting = document["pending_review"].int ?: 0
            if (waiting > 0) InlineButton("$waiting waiting for review", LocalPalette.current.warn) { actions.open(Section.Review) }
        }
    }
}

@Composable
fun OriginalButton(onClick: () -> Unit) {
    InlineButton("Save original…", onClick = onClick)
}

@Composable
private fun Analyte(analyte: JsonElement, records: Map<String?, JsonElement>, format: Format, modifier: Modifier) {
    val points = analyte["points"].items
    fun printed(point: JsonElement?, key: String) =
        point["record_ids"].strings.mapNotNull { records[it][key].str?.takeIf(String::isNotEmpty) }.distinct().joinToString(" / ")

    Panel(modifier = modifier) {
        PanelTitle(analyte["display"].str ?: printed(points.firstOrNull(), "analyte_name_as_printed"))
        Muted(listOfNotNull(analyte["display_zh"].str, analyte["code"].str).joinToString(" · "))
        if (analyte["units_differ"].bool) Box(Modifier.padding(top = 4.dp)) { Pill("units differ") }
        Divided(points.sortedBy { it["date"].str.orEmpty() }) { point ->
            Column(Modifier.padding(vertical = 8.dp).semantics(mergeDescendants = true) {}) {
                FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, itemVerticalAlignment = Alignment.CenterVertically) {
                    Muted(format.date(point["date"].str), Modifier.padding(end = 12.dp))
                    LabValue(point, MaterialTheme.typography.bodyLarge)
                }
                val line = listOfNotNull(
                    point["ref_text_as_printed"].str?.takeIf { it.isNotEmpty() }?.let { "ref $it" },
                    printed(point, "panel_as_printed").takeIf { it.isNotEmpty() }, point["provider"].str,
                ).joinToString(" · ")
                if (line.isNotEmpty()) Muted(line)
            }
        }
    }
}

/** A value and, if the report prints one, its flag. Every printed flag looks the same. */
@Composable
fun LabValue(record: JsonElement, style: TextStyle) {
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(Format.lab(record), style = style, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f, fill = false))
        record["flag_as_printed"].str?.takeIf { it.isNotEmpty() }?.let { flag ->
            Text(
                flag, style = style, fontWeight = FontWeight.Bold, color = LocalPalette.current.warn,
                modifier = Modifier.semantics { contentDescription = "flag $flag as printed on the report" },
            )
        }
    }
}
