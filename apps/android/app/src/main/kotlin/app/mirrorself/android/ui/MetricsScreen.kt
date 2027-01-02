package app.mirrorself.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.AssistChip
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.mirrorself.android.R
import app.mirrorself.android.core.ChartPoint
import app.mirrorself.android.core.DayAxis
import app.mirrorself.android.core.Format
import app.mirrorself.android.core.get
import app.mirrorself.android.core.num
import app.mirrorself.android.core.str
import kotlinx.coroutines.launch

private val PRESETS = listOf(
    "Meetings, sleep and resting heart rate" to MetricChoice("ms:meeting_minutes", listOf("ms:sleep_asleep_total", "ms:resting_hr"), Range.All),
    "Spending and steps" to MetricChoice("ms:spend", listOf("ms:steps"), Range.All),
    "Sleep and HRV" to MetricChoice("ms:sleep_asleep_total", listOf("ms:hrv_sdnn"), Range.Days90),
)

@Composable
fun MetricsScreen(model: MetricsModel) {
    LoadedPage(model.page, "Each day next to the metric’s own 28-day baseline. Add metrics to line them up on the same dates.") { page ->
        item { Controls(page, model) }
        val axis = DayAxis.of(page.series.map { it.points }) ?: DayAxis(0, 1)
        if (page.codes.isEmpty()) item { Empty("No metric has data yet.") }
        items(page.series, key = { it.code }) { series ->
            SeriesPanel(
                series, axis, page.choice.bucket,
                onRemove = if (series.code == page.choice.code) null else ({ model.choose(page.choice.copy(added = page.choice.added - series.code)) }),
            )
        }
        item { Notes(listOf("Values are informational, not medical advice. Baselines are the mean of the previous 28 days with data (at least 7).")) }
    }
}

@Composable
private fun Controls(page: MetricsPage, model: MetricsModel) {
    var choosing by remember { mutableStateOf<Boolean?>(null) }
    val choice = model.choice
    val title = page.codes.find { it.code == page.choice.code }?.title ?: "Choose a metric"
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = { choosing = false }, contentPadding = PaddingValues(start = 16.dp, end = 10.dp)) {
                Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                Icon(painterResource(R.drawable.ic_expand_more), contentDescription = null)
            }
            OutlinedButton(onClick = { choosing = true }, contentPadding = PaddingValues(start = 10.dp, end = 16.dp)) {
                Icon(painterResource(R.drawable.ic_add), contentDescription = null)
                Text("Add a metric")
            }
        }
        Choices(Range.entries.map { it to it.title }, choice.range) { model.choose(page.choice.copy(range = it, bucket = choice.bucket)) }
        Choices(Bucket.entries.map { it to it.title }, choice.bucket) { model.choose(page.choice.copy(range = choice.range, bucket = it)) }
        Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Muted("Try:")
            for ((name, preset) in PRESETS) {
                // A preset for data this home does not have would show something else.
                if (preset.all.all { code -> page.codes.any { it.code == code } }) AssistChip(onClick = { model.choose(preset) }, label = { Text(name, maxLines = 1) })
            }
        }
    }
    choosing?.let { adding ->
        MetricSheet(
            codes = if (adding) page.codes.filter { it.code !in page.choice.all } else page.codes,
            title = if (adding) "Add a metric below" else "Choose a metric",
            current = if (adding) null else page.choice.code,
            onClose = { choosing = null },
            onPick = { code -> model.choose(if (adding) page.choice.copy(added = page.choice.added + code) else page.choice.copy(code = code, added = page.choice.added - code)) },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MetricSheet(codes: List<MetricInfo>, title: String, current: String?, onClose: () -> Unit, onPick: (String) -> Unit) {
    val sheet = rememberModalBottomSheetState()
    val scope = rememberCoroutineScope()
    ModalBottomSheet(onDismissRequest = onClose, sheetState = sheet) {
        LazyColumn(contentPadding = PaddingValues(start = 24.dp, end = 24.dp, bottom = 32.dp)) {
            item { PanelTitle(title, Modifier.padding(bottom = 8.dp)) }
            for ((category, metrics) in codes.groupBy { it.category }.toSortedMap()) {
                item {
                    Text(
                        Format.label(category), style = MaterialTheme.typography.labelLarge, color = LocalPalette.current.muted,
                        modifier = Modifier.padding(top = 14.dp, bottom = 2.dp).semantics { heading() },
                    )
                }
                items(metrics, key = { it.code }) { metric ->
                    Text(
                        metric.title,
                        style = MaterialTheme.typography.bodyLarge,
                        fontWeight = if (metric.code == current) FontWeight.Bold else null,
                        color = if (metric.code == current) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                        modifier = Modifier.fillMaxWidth().clickable(role = Role.Button) {
                            onPick(metric.code)
                            scope.launch { sheet.hide() }.invokeOnCompletion { onClose() }
                        }.heightIn(min = 48.dp).padding(vertical = 12.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun SeriesPanel(series: Series, axis: DayAxis, bucket: Bucket, onRemove: (() -> Unit)?) {
    val format = LocalFormat.current
    val unit = series.unit
    Panel {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                PanelTitle(series.title)
                Muted(listOf(Format.unit(unit), "daily ${series.stat}", if (bucket == Bucket.Day) "" else "by ${bucket.key}").filter { it.isNotEmpty() }.joinToString(" · "))
            }
            if (onRemove != null) IconButton(onClick = onRemove) { Icon(painterResource(R.drawable.ic_close), "Remove ${series.title}") }
        }
        Spacer(Modifier.height(10.dp))
        SeriesChart(
            points = series.points, axis = axis, bars = series.bars, unit = unit,
            description = describe(series, format),
            readout = { p -> title(p, bucket, format) to details(p, unit, format) },
        )
        if (series.points.isNotEmpty()) {
            if (!series.bars && bucket == Bucket.Day) SeriesLegend()
            Summary(series, format)
        }
    }
}

private fun title(p: ChartPoint, bucket: Bucket, format: Format) = when (bucket) {
    Bucket.Day -> format.longDay(p.date)
    Bucket.Week -> "Week of ${format.date(p.date)}"
    Bucket.Month -> "Month of ${format.date(p.date)}"
}

private fun details(p: ChartPoint, unit: String?, format: Format) = listOfNotNull(
    format.value(p.value, unit),
    p.baseline?.let { "28-day baseline ${format.value(it, unit)}" },
    p.z?.let(format::z),
    p.samples?.takeIf { it > 0 }?.let { Format.count(it, "sample") },
).joinToString(" · ")

/** The chart in words, for a screen reader. */
private fun describe(series: Series, format: Format): String {
    if (series.points.isEmpty()) return "${series.title}: no data in this range."
    val notable = series.points.count { it.notable }
    return buildString {
        append("Chart of ${series.title}, ${format.range(series.points.first().date, series.points.last().date)}. ")
        append("Lowest ${format.value(series.points.minOf { it.value }, series.unit)}, highest ${format.value(series.points.maxOf { it.value }, series.unit)}.")
        if (!series.bars && notable > 0) append(" ${Format.count(notable, "day")} 2 standard deviations or more from the baseline.")
    }
}

@Composable
private fun Summary(series: Series, format: Format) {
    val s = series.summary
    val unit = series.unit
    if ((s["n_days"].num ?: 0.0) <= 0) return
    fun extreme(name: String) = "${format.value(s[name]["value"].num, unit)} (${format.dayAndMonth(s[name]["date"].str)})"
    val slope = s["slope_per_30_days"].num
    val facts = listOf(
        "Days" to format.number(s["n_days"].num, 0), "Mean" to format.value(s["mean"].num, unit), "SD" to format.number(s["sd"].num),
        "Min" to extreme("min"), "Max" to extreme("max"),
        "First 7 days" to format.value(s["first_7_days_mean"].num, unit), "Last 7 days" to format.value(s["last_7_days_mean"].num, unit),
        "Trend / 30 days" to (slope?.let { "${if (it > 0) "+" else ""}${format.number(it)}" } ?: "–"),
    )
    Line(Modifier.padding(vertical = 12.dp))
    CardGrid(facts, minWidth = 130.dp, stretch = false) { (name, value), modifier ->
        Column(modifier.semantics(mergeDescendants = true) {}) {
            Muted(name)
            Text(value, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
        }
    }
}
