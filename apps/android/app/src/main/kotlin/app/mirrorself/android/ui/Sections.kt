package app.mirrorself.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import app.mirrorself.android.core.Format
import app.mirrorself.android.core.decimal
import app.mirrorself.android.core.fields
import app.mirrorself.android.core.get
import app.mirrorself.android.core.int
import app.mirrorself.android.core.items
import app.mirrorself.android.core.num
import app.mirrorself.android.core.str
import app.mirrorself.android.core.strings
import kotlinx.serialization.json.JsonElement

// ---------- Overview ----------

@Composable
fun OverviewScreen(home: HomeModel, actions: Actions) {
    val format = LocalFormat.current
    LoadedPage(home.overview, "What this home holds, and the latest value of each key metric next to its own 28-day baseline.") { (o, notable) ->
        item {
            CardGrid(o["latest"].items, minWidth = 158.dp) { m, modifier ->
                val whole = format.value(m["value"].num, m["unit"].str)
                val unit = Format.unit(m["unit"].str).takeIf { it.isNotEmpty() && whole.endsWith(" $it") }.orEmpty()
                StatCard(
                    label = m["display"].str.orEmpty(),
                    value = whole.removeSuffix(" $unit"),
                    unit = unit,
                    meta = listOfNotNull(
                        format.date(m["date"].str),
                        m["baseline_28d"].num?.let { "28-day baseline ${format.value(it, m["unit"].str)}" },
                        m["z"].num?.let(format::z),
                    ).joinToString(" · "),
                    modifier = modifier,
                    onClick = { actions.metric(m["code"].str.orEmpty()) },
                )
            }
        }
        item {
            CardGrid(listOf(0, 1), minWidth = 320.dp, stretch = false) { which, modifier ->
                if (which == 0) Panel(modifier, title = "In the vault") { Divided(vault(o, format)) { (name, count, detail) -> NameAndValue(name, count, detail = detail) } }
                else Panel(modifier, title = "Notable days") { NotableDays(notable["items"].items, actions) }
            }
        }
        item {
            Panel(title = "Devices and apps") {
                Divided(o["sources"].items) { s ->
                    val skipped = s["duplicates_skipped"].num ?: 0.0
                    NameAndValue(
                        name = s["source"].str.orEmpty(),
                        value = "${format.number(s["samples"].num, 0)} samples",
                        detail = listOfNotNull(
                            s["kind"].str,
                            if (skipped > 0) "${format.number(skipped, 0)} duplicates skipped" else null,
                            format.range(s["first_date"].str, s["last_date"].str),
                        ).joinToString(" · "),
                    )
                }
            }
        }
        val coverage = o["coverage"].items.groupBy { it["category"].str.orEmpty() }.toSortedMap()
        item {
            CardGrid(coverage.entries.toList(), minWidth = 320.dp, stretch = false) { (category, metrics), modifier ->
                Panel(modifier, title = "Coverage: ${Format.label(category).replaceFirstChar { it.lowercase() }}") {
                    Divided(metrics) { m ->
                        NameAndValue(
                            name = m["display"].str.orEmpty(),
                            value = Format.count(m["days_with_data"].int ?: 0, "day"),
                            detail = "${format.range(m["first_date"].str, m["last_date"].str)} · ${format.number(m["samples"].num, 0)} samples",
                            // Lab analytes have reports, not a daily series.
                            onClick = { if (category == "labs") actions.open(Section.Labs) else actions.metric(m["code"].str.orEmpty()) },
                        )
                    }
                }
            }
        }
        item { Notes(o["notes"].strings) }
    }
}

private fun vault(o: JsonElement, format: Format): List<Triple<String, String, String>> {
    val events = o["events"].items.associateBy { it["type"].str }
    fun dates(type: String) = events[type]?.let { format.range(it["first_date"].str, it["last_date"].str) }.orEmpty()
    fun count(type: String) = events[type]["count"].str ?: "0"
    val money = o["transactions"][0]
    val documents = o["documents"]
    val files = o["items"].items
    return listOf(
        Triple("Raw objects", o["raw_objects"]["count"].str ?: "0", o["raw_objects"]["last_received"].str?.let { "last import ${format.stamp(it)}" }.orEmpty()),
        Triple("Sleep sessions", count("sleep"), dates("sleep")),
        Triple("Workouts", count("workout"), dates("workout")),
        Triple("Meetings", count("meeting"), dates("meeting")),
        Triple(
            "Transactions", money["count"].str ?: "0",
            money?.let { "${format.money(it["counted_spend"].decimal, "CNY")} counted spend · ${format.range(it["first_date"].str, it["last_date"].str)}" }.orEmpty(),
        ),
        Triple(
            "Checkup reports", count("checkup"),
            if ((documents["count"].int ?: 0) > 0) "${documents["lab_results"].str ?: "0"} lab values · ${documents["pending_review"].str ?: "0"} waiting for review" else "",
        ),
        Triple("Imaging studies", count("imaging_study"), dates("imaging_study")),
        Triple("Files", "${files.sumOf { it["count"].int ?: 0 }}", files.joinToString(" · ") { Format.count(it["count"].int ?: 0, it["type"].str.orEmpty()) }),
    )
}

@Composable
private fun NotableDays(days: List<JsonElement>, actions: Actions) {
    if (days.isEmpty()) Empty("No day stands out from its baseline.")
    Divided(days) { day ->
        Row(
            Modifier.fillMaxWidth().clickable { actions.metric(day["data"]["code"].str.orEmpty()) }.heightIn(min = 48.dp).padding(vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Dot(LocalPalette.current.notable, Modifier.padding(top = 5.dp))
            Column {
                Text(day["title"].str.orEmpty(), style = MaterialTheme.typography.bodyMedium)
                Muted(LocalFormat.current.date(day["local_date"].str))
            }
        }
    }
    Muted("Days at least 2 SD from the metric’s own 28-day baseline.", Modifier.padding(top = 8.dp))
}

// ---------- Timeline ----------

private val TIMELINE_TYPES = listOf(
    "" to "Everything", "sleep" to "Sleep", "workout" to "Workouts", "meeting" to "Meetings", "transaction" to "Money",
    "metric_deviation" to "Notable days", "checkup" to "Checkups", "imaging_study" to "Imaging", "photo,document" to "Files",
)
private val TYPE_LABEL = mapOf(
    "sleep" to "Sleep", "workout" to "Workout", "meeting" to "Meeting", "transaction" to "Payment", "metric_deviation" to "Notable",
    "checkup" to "Checkup", "imaging_study" to "Imaging", "photo" to "Photo", "document" to "Document",
)

/** A day, not a moment: their start is midnight UTC or the night's. */
private val DATE_ONLY = setOf("sleep", "checkup", "imaging_study", "metric_deviation")
private val HIDDEN = setOf("observation_ids", "record_ids", "event_id", "fetched_at", "recurring_event_id", "raw_id")

@Composable
private fun typeColor(type: String?): Color = with(LocalPalette.current) {
    when (type) {
        "sleep" -> sleep
        "workout" -> workout
        "meeting" -> meeting
        "transaction" -> transaction
        "metric_deviation" -> notable
        "checkup", "imaging_study" -> checkup
        "photo", "document" -> item
        else -> faint
    }
}

@Composable
fun TimelineScreen(model: TimelineModel) {
    val format = LocalFormat.current
    val opened = remember { mutableStateMapOf<String, Boolean>() }
    val list = rememberLazyListState()
    // The next page is fetched a screen before it is needed.
    val nearEnd = list.layoutInfo.visibleItemsInfo.lastOrNull()?.let { it.index >= list.layoutInfo.totalItemsCount - 15 } ?: false
    LaunchedEffect(nearEnd, model.next, model.loading, model.error) { if (nearEnd && model.error == null) model.more() }

    PullToRefreshBox(isRefreshing = model.refreshing, onRefresh = model::load, modifier = Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
            LazyColumn(
                state = list,
                modifier = Modifier.widthIn(max = 1080.dp).fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 32.dp),
            ) {
                item {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Subtitle("Every source on one line, newest first. Tap a row for its details.")
                        Choices(TIMELINE_TYPES, model.types) { model.filter(types = it) }
                        Choices(Range.entries.map { it to it.title }, model.range) { model.filter(range = it) }
                    }
                }
                itemsIndexed(model.entries, key = { i, e -> e["id"].str?.let { "$it#$i" } ?: i }) { i, entry ->
                    val day = entry["local_date"].str
                    if (i == 0 || model.entries[i - 1]["local_date"].str != day) {
                        Text(
                            format.longDay(day), style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.padding(top = 18.dp, bottom = 4.dp).semantics { heading() },
                        )
                    }
                    val id = entry["id"].str ?: "$i"
                    TimelineRow(entry, opened[id] == true) { opened[id] = opened[id] != true }
                }
                model.error?.let { error -> item { ErrorBox(error, onRetry = { if (model.started) model.more() else model.load() }) } }
                if (model.loading && !model.refreshing) item { LoadingBox() }
                if (model.started && model.entries.isEmpty()) item { Empty("Nothing on the timeline for this filter.") }
            }
        }
    }
}

@Composable
private fun TimelineRow(entry: JsonElement, open: Boolean, onToggle: () -> Unit) {
    val format = LocalFormat.current
    val type = entry["type"].str
    val time = if (type in DATE_ONLY) "" else format.timeOn(entry["local_date"].str, entry["start"].str)
    Column(
        Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onToggle)
            .semantics { stateDescription = if (open) "Details shown" else "Details hidden" }.heightIn(min = 48.dp).padding(vertical = 8.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Dot(typeColor(type), Modifier.padding(top = 5.dp))
            Column {
                Text(entry["title"].str.orEmpty(), style = MaterialTheme.typography.bodyMedium)
                Muted(listOf(time, TYPE_LABEL[type] ?: Format.label(type.orEmpty())).filter { it.isNotEmpty() }.joinToString(" · "))
                if (open) {
                    Column(Modifier.padding(top = 6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        for ((name, value) in entry["data"].fields) {
                            val text = if (name in HIDDEN) null else format.detail(value)
                            if (text != null) {
                                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Muted("${Format.label(name)}:")
                                    Text(text, style = MaterialTheme.typography.bodySmall)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------- Audit log ----------

@Composable
fun AuditScreen(audit: Loaded<JsonElement>) {
    val format = LocalFormat.current
    LoadedPage(audit, "Every read by an agent or API client, newest first. This app’s own reads appear as “rest”.") { d ->
        val rows = d["items"].items
        if (rows.isEmpty()) item { Empty("Nothing was read yet.") }
        itemsIndexed(rows) { _, r ->
            Column(Modifier.semantics(mergeDescendants = true) {}) {
                FlowRow(
                    Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp),
                    itemVerticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(r["action"].str.orEmpty(), style = MaterialTheme.typography.bodyMedium, fontFamily = FontFamily.Monospace)
                    val outcome = r["outcome"].str.orEmpty()
                    Pill(outcome, if (outcome == "ok") Tone.Good else Tone.Bad)
                }
                Muted(
                    listOfNotNull(
                        format.stamp(r["ts"].str), r["actor"].str, r["client_id"].str, r["scope"].str,
                        r["rows"].int?.let { Format.count(it, "row") },
                    ).joinToString(" · "),
                    Modifier.padding(top = 4.dp),
                )
                Line(Modifier.padding(top = 12.dp))
            }
        }
    }
}
