package app.mirrorself.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import app.mirrorself.android.R
import app.mirrorself.android.core.DayAxis
import app.mirrorself.android.core.Format
import app.mirrorself.android.core.decimal
import app.mirrorself.android.core.get
import app.mirrorself.android.core.num
import app.mirrorself.android.core.str
import app.mirrorself.android.core.strings
import java.math.BigDecimal
import kotlinx.serialization.json.JsonElement

private val DIRECTIONS = listOf("" to "All", "expense" to "Expenses", "income" to "Income", "neutral" to "Other")

@Composable
fun MoneyScreen(money: Loaded<MoneyPage>) {
    val format = LocalFormat.current
    var direction by remember { mutableStateOf("") }
    var filter by remember { mutableStateOf("") }
    val summary = money.value?.first["summary"]
    val subtitle = if (money.value == null) "Bills imported from Alipay." else "Bills imported from Alipay, ${format.range(summary["first_date"].str, summary["last_date"].str)}."
    LoadedPage(money, subtitle) { page ->
        val currency = summary["currency"].str ?: "CNY"
        fun amount(value: BigDecimal?) = format.money(value ?: BigDecimal.ZERO, currency)
        item {
            val cards = listOf(
                Triple("Counted spend", amount(summary["counted_spend"].decimal), "paid expenses minus refunds"),
                Triple("Income", amount(summary["income"].decimal), null),
                Triple("Transactions", summary["matched"].str ?: "${page.transactions.size}", null),
                Triple("Merchants", "${page.transactions.distinctBy { it["counterparty"].str }.size}", null),
            )
            CardGrid(cards, minWidth = 158.dp) { (label, value, meta), modifier -> StatCard(label, value, meta, modifier) }
        }
        item {
            Panel(title = "Daily spend") {
                val first = Format.parseDay(summary["first_date"].str)?.toEpochDay()
                val last = Format.parseDay(summary["last_date"].str)?.toEpochDay()
                SeriesChart(
                    points = page.spend,
                    axis = if (first != null && last != null) DayAxis(first, last) else DayAxis(0, 1),
                    bars = true, unit = currency,
                    description = "Chart of daily spend, ${format.range(summary["first_date"].str, summary["last_date"].str)}. " +
                        "Highest ${amount(page.spend.maxOfOrNull { it.value }?.toBigDecimal())}.",
                    readout = { format.longDay(it.date) to amount(it.value.toBigDecimal()) },
                )
            }
        }
        item {
            CardGrid(listOf("category" to "By category", "counterparty" to "Top merchants"), minWidth = 320.dp, stretch = false) { (key, title), modifier ->
                Panel(modifier, title = title) { AmountBars(largest(page.transactions, key)) { amount(it.toBigDecimal()) } }
            }
        }
        item {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                PanelTitle("Transactions", Modifier.padding(top = 8.dp))
                OutlinedTextField(
                    value = filter, onValueChange = { filter = it }, singleLine = true,
                    label = { Text("Filter by merchant, item or category") },
                    leadingIcon = { Icon(painterResource(R.drawable.ic_search), contentDescription = null) },
                    modifier = Modifier.fillMaxWidth(),
                )
                Choices(DIRECTIONS, direction) { direction = it }
            }
        }
        val needle = filter.trim()
        val rows = page.transactions.filter { t ->
            (direction.isEmpty() || t["direction"].str == direction) &&
                (needle.isEmpty() || listOf("counterparty", "item", "category").any { t[it].str?.contains(needle, ignoreCase = true) == true })
        }
        if (rows.isEmpty()) item { Empty("No transactions match.") }
        itemsIndexed(rows) { _, t -> Transaction(t) }
        item { Notes(page.first["notes"].strings) }
    }
}

/** What was spent per [key], the ten largest. */
private fun largest(transactions: List<JsonElement>, key: String): List<Pair<String, Double>> =
    transactions.filter { (it["counted_spend"].num ?: 0.0) > 0 }
        .groupBy({ it[key].str ?: "–" }, { it["counted_spend"].num ?: 0.0 })
        .map { (name, amounts) -> name to amounts.sum() }
        .sortedByDescending { it.second }.take(10)

@Composable
private fun Transaction(t: JsonElement) {
    val format = LocalFormat.current
    val currency = t["currency"].str
    val sign = when (t["direction"].str) {
        "income" -> "+"
        "expense" -> "−"
        else -> ""
    }
    val amount = t["amount"].decimal
    val counted = t["counted_spend"].decimal ?: BigDecimal.ZERO
    Column(Modifier.semantics(mergeDescendants = true) {}) {
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(t["counterparty"].str ?: "–", style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(end = 12.dp))
            Text("$sign${format.money(amount, currency)}", style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.SemiBold)
        }
        t["item"].str?.takeIf { it.isNotEmpty() }?.let { Muted(it) }
        FlowRow(
            Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            val time = t["local_time"].str?.drop(11)?.take(5).orEmpty()
            Muted(listOfNotNull("${format.dayAndMonth(t["local_date"].str)} $time".trim(), t["category"].str?.takeIf { it.isNotEmpty() }).joinToString(" · "))
            Pill(t["status"].str ?: t["direction"].str.orEmpty())
            // Said only where it is not the amount itself.
            if (amount == null || counted.compareTo(amount) != 0) Muted("counted ${if (counted.signum() == 0) "0" else format.money(counted, currency)}")
        }
        Line(Modifier.padding(top = 12.dp))
    }
}
