package app.mirrorself.android.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * A section that is one answer of the home: pull to refresh, and an error keeps
 * what was there. [without] shows for as long as there is no answer at all.
 */
@Composable
fun <T : Any> LoadedPage(loaded: Loaded<T>, subtitle: String?, without: LazyListScope.() -> Unit = {}, content: LazyListScope.(T) -> Unit) {
    val value = loaded.value
    val error = loaded.error
    PullToRefreshBox(isRefreshing = loaded.loading && value != null, onRefresh = loaded::load, modifier = Modifier.fillMaxSize()) {
        PageList {
            if (subtitle != null) item(key = "subtitle") { Subtitle(subtitle) }
            if (error != null) item(key = "error") { ErrorBox(error, onRetry = loaded::load) }
            if (value != null) {
                content(value)
            } else {
                without()
                if (error == null) item(key = "loading") { LoadingBox() }
            }
        }
    }
}

/** The scrolling body of a section, no wider than reads well. */
@Composable
fun PageList(content: LazyListScope.() -> Unit) {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
        LazyColumn(
            modifier = Modifier.widthIn(max = 1080.dp).fillMaxSize(),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 32.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
            content = content,
        )
    }
}

@Composable
fun Subtitle(text: String) {
    Text(text, style = MaterialTheme.typography.bodyMedium, color = LocalPalette.current.muted)
}

@Composable
fun LoadingBox() {
    Box(Modifier.fillMaxWidth().padding(vertical = 48.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
}

@Composable
fun ErrorBox(text: String, onRetry: (() -> Unit)? = null) {
    Surface(
        color = MaterialTheme.colorScheme.errorContainer,
        contentColor = MaterialTheme.colorScheme.onErrorContainer,
        shape = MaterialTheme.shapes.medium,
        modifier = Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(text, style = MaterialTheme.typography.bodyMedium)
            if (onRetry != null) Button(onClick = onRetry) { Text("Try again") }
        }
    }
}

@Composable
fun Panel(modifier: Modifier = Modifier, title: String? = null, content: @Composable ColumnScope.() -> Unit) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = MaterialTheme.shapes.medium,
        border = BorderStroke(1.dp, LocalPalette.current.line),
        modifier = modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 14.dp)) {
            if (title != null) {
                PanelTitle(title)
                Spacer(Modifier.height(8.dp))
            }
            content()
        }
    }
}

@Composable
fun PanelTitle(text: String, modifier: Modifier = Modifier) {
    Text(text, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold, modifier = modifier.semantics { heading() })
}

@Composable
fun Muted(text: String, modifier: Modifier = Modifier) {
    Text(text, style = MaterialTheme.typography.bodySmall, color = LocalPalette.current.muted, modifier = modifier)
}

@Composable
fun Empty(text: String) {
    Box(Modifier.fillMaxWidth().padding(vertical = 20.dp), contentAlignment = Alignment.Center) {
        Text(text, style = MaterialTheme.typography.bodyMedium, color = LocalPalette.current.muted)
    }
}

@Composable
fun Line(modifier: Modifier = Modifier) {
    HorizontalDivider(modifier, color = LocalPalette.current.line)
}

/** What the home says about its own numbers. */
@Composable
fun Notes(notes: List<String>) {
    if (notes.isEmpty()) return
    val line = LocalPalette.current.line
    Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min)) {
        Box(Modifier.padding(end = 12.dp).width(3.dp).fillMaxHeight().background(line))
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) { notes.forEach { Muted(it) } }
    }
}

/** A link in the text column: its words line up with the lines around it. */
@Composable
fun InlineButton(text: String, color: Color = MaterialTheme.colorScheme.primary, onClick: () -> Unit) {
    // A minimum of its own, or a short text is centred in the 58 dp of a button.
    TextButton(onClick = onClick, modifier = Modifier.defaultMinSize(minWidth = 1.dp), contentPadding = PaddingValues(vertical = 8.dp)) { Text(text, color = color) }
}

enum class Tone { Plain, Good, Warn, Bad }

@Composable
fun Pill(text: String, tone: Tone = Tone.Plain) {
    val p = LocalPalette.current
    val (back, ink) = when (tone) {
        Tone.Plain -> MaterialTheme.colorScheme.background to p.muted
        Tone.Good -> MaterialTheme.colorScheme.background to p.good
        Tone.Warn -> p.warnSoft to p.warn
        Tone.Bad -> p.badSoft to p.bad
    }
    Surface(
        color = back,
        shape = MaterialTheme.shapes.small,
        border = if (tone == Tone.Plain || tone == Tone.Good) BorderStroke(1.dp, p.line) else null,
    ) {
        Text(
            text, color = ink, style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.SemiBold,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
        )
    }
}

/** One choice out of a few: they wrap, so the current one is always in sight, and many scroll. */
@Composable
fun <T> Choices(options: List<Pair<T, String>>, current: T, modifier: Modifier = Modifier, onPick: (T) -> Unit) {
    val chips = @Composable {
        for ((value, text) in options) {
            FilterChip(selected = value == current, onClick = { if (value != current) onPick(value) }, label = { Text(text, maxLines = 1) })
        }
    }
    val gap = Arrangement.spacedBy(8.dp)
    if (options.size <= 4) FlowRow(modifier.fillMaxWidth(), horizontalArrangement = gap) { chips() }
    else Row(modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = gap) { chips() }
}

@Composable
fun StatCard(label: String, value: String, meta: String?, modifier: Modifier = Modifier, unit: String = "", onClick: (() -> Unit)? = null) {
    val p = LocalPalette.current
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = MaterialTheme.shapes.medium,
        border = BorderStroke(1.dp, p.line),
        modifier = modifier.fillMaxWidth(),
    ) {
        Column((if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier).fillMaxSize().padding(horizontal = 14.dp, vertical = 12.dp)) {
            Text(label, style = MaterialTheme.typography.labelLarge, color = p.muted)
            Text(
                buildAnnotatedString {
                    append(value)
                    if (unit.isNotEmpty()) withStyle(SpanStyle(fontSize = MaterialTheme.typography.bodyMedium.fontSize, color = p.muted)) {
                        // A unit moves to the next line whole, not at its slash.
                        append(" ${unit.replace("/", "/\u2060")}")
                    }
                },
                style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold,
            )
            if (!meta.isNullOrEmpty()) Muted(meta)
        }
    }
}

/** As many equal columns as fit; cards in a row are as tall as the tallest. */
@Composable
fun <T> CardGrid(items: List<T>, minWidth: Dp, modifier: Modifier = Modifier, stretch: Boolean = true, card: @Composable (T, Modifier) -> Unit) {
    // Larger text needs wider cards.
    val scaled = minWidth * LocalDensity.current.fontScale.coerceAtLeast(1f)
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val columns = ((maxWidth + GAP) / (scaled + GAP)).toInt().coerceIn(1, maxOf(1, items.size))
        Column(verticalArrangement = Arrangement.spacedBy(GAP)) {
            for (row in items.chunked(columns)) {
                Row(if (stretch) Modifier.height(IntrinsicSize.Min) else Modifier, horizontalArrangement = Arrangement.spacedBy(GAP)) {
                    for (item in row) card(item, Modifier.weight(1f).then(if (stretch) Modifier.fillMaxHeight() else Modifier))
                    repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

private val GAP = 12.dp

/** A name with its value at the other end, and below each other when the text is large. */
@Composable
fun NameAndValue(name: String, value: String, modifier: Modifier = Modifier, detail: String? = null, onClick: (() -> Unit)? = null) {
    Column(
        modifier.fillMaxWidth().then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .semantics(mergeDescendants = true) {}.heightIn(min = if (onClick != null) 48.dp else 0.dp).padding(vertical = 8.dp),
        verticalArrangement = Arrangement.Center,
    ) {
        FlowRow(horizontalArrangement = Arrangement.SpaceBetween, modifier = Modifier.fillMaxWidth()) {
            Text(
                name, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(end = 12.dp),
                color = if (onClick != null) MaterialTheme.colorScheme.primary else Color.Unspecified,
            )
            Text(value, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
        }
        if (!detail.isNullOrEmpty()) Muted(detail)
    }
}

@Composable
fun Dot(color: Color, modifier: Modifier = Modifier, size: Dp = 10.dp) {
    Box(modifier.size(size).background(color, CircleShape))
}

@Composable
fun <T> Divided(items: List<T>, row: @Composable (T) -> Unit) {
    items.forEachIndexed { i, item ->
        if (i > 0) Line()
        row(item)
    }
}
