package app.mirrorself.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import app.mirrorself.android.R
import app.mirrorself.android.core.Format
import app.mirrorself.android.core.get
import app.mirrorself.android.core.items
import app.mirrorself.android.core.str

@Composable
fun SearchScreen(model: SearchModel, actions: Actions) {
    val format = LocalFormat.current
    val focus = LocalFocusManager.current
    val field = remember { FocusRequester() }
    var typed by remember { mutableStateOf(model.query) }
    LaunchedEffect(Unit) { if (model.query.isEmpty()) field.requestFocus() }
    fun go() {
        focus.clearFocus()
        model.search(typed)
    }
    PageList {
        item { Subtitle("Full-text search across every source. Chinese, Japanese and Korean match by substring.") }
        item {
            Row(verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(
                    value = typed, onValueChange = { typed = it }, singleLine = true,
                    label = { Text("Search") }, placeholder = { Text("Events, merchants, people, files, metrics…", maxLines = 1) },
                    trailingIcon = { IconButton(onClick = ::go) { Icon(painterResource(R.drawable.ic_search), "Search") } },
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search, autoCorrectEnabled = false),
                    keyboardActions = KeyboardActions(onSearch = { go() }),
                    modifier = Modifier.fillMaxWidth().focusRequester(field),
                )
            }
        }
        model.results.error?.let { item { ErrorBox(it, onRetry = model.results::load) } }
        if (model.results.loading) item { LoadingBox() }
        val found = model.results.value
        if (found != null) {
            val rows = found["results"].items
            if (rows.isEmpty()) item { Empty("Nothing matches “${model.query}”.") }
            itemsIndexed(rows) { _, r ->
                val metric = r["kind"].str == "metric"
                Column(if (metric) Modifier.fillMaxWidth().clickable { actions.metric(r["id"].str.orEmpty()) } else Modifier.fillMaxWidth()) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp),
                        itemVerticalAlignment = Alignment.CenterVertically,
                    ) {
                        Pill(r["kind"].str.orEmpty())
                        r["local_date"].str?.let { Muted(format.date(it)) }
                    }
                    Text(
                        r["title"].str.orEmpty(), style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.SemiBold,
                        color = if (metric) MaterialTheme.colorScheme.primary else Color.Unspecified, modifier = Modifier.padding(top = 4.dp),
                    )
                    val snippet = Format.plainText(r["snippet"])
                    if (snippet.isNotEmpty()) {
                        Text(marked(snippet, LocalPalette.current.warnSoft), style = MaterialTheme.typography.bodySmall, color = LocalPalette.current.muted)
                    }
                    Line(Modifier.padding(top = 12.dp))
                }
            }
        }
    }
}

private val MARK = Regex("\\[([^\\]]*)]")

/** The home puts what matched in brackets; here it gets a background instead. */
fun marked(snippet: String, color: Color): AnnotatedString = buildAnnotatedString {
    var at = 0
    for (match in MARK.findAll(snippet)) {
        append(snippet.substring(at, match.range.first))
        withStyle(SpanStyle(background = color)) { append(match.groupValues[1]) }
        at = match.range.last + 1
    }
    append(snippet.substring(at))
}
