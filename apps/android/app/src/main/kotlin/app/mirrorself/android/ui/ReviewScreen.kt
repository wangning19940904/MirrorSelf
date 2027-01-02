package app.mirrorself.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.mirrorself.android.core.Format
import app.mirrorself.android.core.decimal
import app.mirrorself.android.core.get
import app.mirrorself.android.core.items
import app.mirrorself.android.core.num
import app.mirrorself.android.core.parseLabInput
import app.mirrorself.android.core.str
import app.mirrorself.android.core.strings
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

private val REASONS = mapOf(
    "low_confidence" to "Low reading confidence",
    "unit_mismatch" to "Unit doesn’t fit this analyte",
    "implausible_value" to "Value outside the plausible range",
    "flag_range_disagree" to "Printed flag disagrees with printed range",
    "unmapped_analyte" to "No code for this name",
    "value_unreadable" to "Value could not be read",
    "report_date_missing" to "No report date found",
)

@Composable
fun ReviewScreen(home: HomeModel, actions: Actions) {
    LoadedPage(home.review, "Values read from reports that need a look before they reach Labs or any agent.") { r ->
        val waiting = r["items"].items
        if (waiting.isEmpty()) item { Empty("Nothing is waiting for review.") }
        items(waiting, key = { it["id"].str.orEmpty() }) { item ->
            ReviewItem(item, enabled = home.deciding == null, actions = actions) { home.decide(item["id"].str.orEmpty(), it) }
        }
        item { Notes(listOf("Your decision is stored in the vault as an operation, so it survives an index rebuild.")) }
    }
}

@Composable
fun ReviewItem(item: JsonElement, enabled: Boolean, actions: Actions, onDecide: (JsonObject) -> Unit) {
    val format = LocalFormat.current
    var editing by remember { mutableStateOf(false) }
    var rejecting by remember { mutableStateOf(false) }
    val printed = item["analyte_name_as_printed"].str.orEmpty()
    Panel {
        PanelTitle(printed)
        val display = item["display"].str
        if (display != null && display != printed) Muted("→ $display${item["code"].str?.let { " ($it)" }.orEmpty()}")
        LabValue(item, MaterialTheme.typography.titleLarge)
        Muted(
            listOfNotNull(
                "ref ${item["ref_text_as_printed"].str ?: "–"}", item["panel_as_printed"].str?.let { "panel $it" },
                "confidence ${format.number(item["confidence"].num, 2)}",
                listOfNotNull(item["provider"].str, format.date(item["report_date"].str)).joinToString(", "), "page ${item["source"]["page"].str ?: "–"}",
            ).joinToString(" · "),
        )
        FlowRow(Modifier.padding(vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            for (reason in item["reasons"].strings) Pill(REASONS[reason] ?: Format.label(reason), Tone.Warn)
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { onDecide(buildJsonObject { put("action", "confirm") }) }, enabled = enabled) { Text("Confirm") }
            OutlinedButton(onClick = { editing = !editing }, enabled = enabled) { Text("Edit") }
            OutlinedButton(onClick = { rejecting = true }, enabled = enabled) { Text("Reject", color = if (enabled) LocalPalette.current.bad else LocalPalette.current.faint) }
            item["source"]["raw_id"].str?.let { raw -> OriginalButton { actions.original(raw, "report") } }
        }
        if (editing) Correction(item, enabled, onDecide)
    }
    if (rejecting) {
        AlertDialog(
            onDismissRequest = { rejecting = false },
            title = { Text("Reject this value?") },
            text = { Text("$printed ${Format.lab(item)} will not reach Labs or any agent. The report itself stays as it is.") },
            confirmButton = {
                TextButton(onClick = {
                    rejecting = false
                    onDecide(buildJsonObject { put("action", "reject") })
                }) { Text("Reject") }
            },
            dismissButton = { TextButton(onClick = { rejecting = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun Correction(item: JsonElement, enabled: Boolean, onDecide: (JsonObject) -> Unit) {
    // A result in words ("negative") is corrected in words; a number stays one.
    val words = item["value"].decimal == null && !item["value_text"].str.isNullOrEmpty()
    val before = item["unit"].str.orEmpty()
    var value by remember { mutableStateOf(item["value"].decimal?.let(Format::plain) ?: item["value_text"].str.orEmpty()) }
    var unit by remember { mutableStateOf(before) }
    val decision = correction(value, unit, before, words)
    Column(Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Muted("Correct to:")
        OutlinedTextField(
            value = value, onValueChange = { value = it }, label = { Text("Value") }, singleLine = true, isError = decision == null,
            supportingText = if (decision == null) ({ Text("Digits, with a point before decimals: 7.2") }) else null,
            keyboardOptions = KeyboardOptions(keyboardType = if (words) KeyboardType.Text else KeyboardType.Decimal), modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(value = unit, onValueChange = { unit = it }, label = { Text("Unit") }, singleLine = true, modifier = Modifier.fillMaxWidth())
        Button(onClick = { decision?.let(onDecide) }, enabled = enabled && decision != null) { Text("Save") }
    }
}

/**
 * The edit to send, or null while the value cannot be one. A comma is refused
 * rather than guessed at: "1,015" is a thousand in one region and one in another.
 */
fun correction(value: String, unit: String, unitBefore: String, words: Boolean): JsonObject? {
    val number = parseLabInput(value)
    val text = value.trim()
    if (number == null && text.isNotEmpty() && !words) return null
    if (text.isEmpty() && unit.trim() == unitBefore) return null
    return buildJsonObject {
        put("action", "edit")
        if (number != null) put("value", number) else if (text.isNotEmpty()) put("value_text", text)
        if (unit.isNotBlank() || unitBefore.isNotEmpty()) put("unit", unit.trim())
    }
}
