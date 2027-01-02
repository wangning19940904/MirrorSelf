package app.mirrorself.android.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import app.mirrorself.android.core.ChartPoint
import app.mirrorself.android.core.DayAxis
import app.mirrorself.android.core.ValueAxis
import app.mirrorself.android.core.runs
import kotlin.math.abs

/**
 * One series over days, drawn like the console's: bars for daily sums, else a
 * line with its dashed 28-day baseline and the notable days marked. Touching or
 * dragging picks a point, which [readout] describes below; the last one is
 * described to begin with, so nothing is hidden behind a gesture.
 */
@Composable
fun SeriesChart(
    points: List<ChartPoint>,
    axis: DayAxis,
    bars: Boolean,
    unit: String?,
    description: String,
    readout: (ChartPoint) -> Pair<String, String>,
) {
    if (points.isEmpty()) {
        Empty("No data in this range.")
        return
    }
    val palette = LocalPalette.current
    val surface = MaterialTheme.colorScheme.surfaceContainerLow
    val format = LocalFormat.current
    val measurer = rememberTextMeasurer()
    val labelStyle = MaterialTheme.typography.labelSmall.copy(color = palette.faint)
    val values = remember(points, bars, unit) { ValueAxis.of(points, bars, unit) }
    var picked by remember(points) { mutableStateOf<ChartPoint?>(null) }
    val fontScale = LocalDensity.current.fontScale.coerceIn(1f, 2f)

    // The plot inside the labels, for drawing and for finding a touched point.
    val frame = remember(values, labelStyle, format, measurer) { ChartFrame(values.ticks.maxOf { measurer.measure(values.label(it, format), labelStyle).size.width }.toFloat()) }
    val pick by rememberUpdatedState { x: Float, width: Float, gap: Float ->
        picked = points.minBy { abs(frame.x(axis, it.day, width, gap, bars) - x) }
    }

    Canvas(
        Modifier.fillMaxWidth().height(170.dp + 24.dp * fontScale)
            .semantics { contentDescription = description }
            .pointerInput(Unit) { detectTapGestures { pick(it.x, size.width.toFloat(), 8.dp.toPx()) } }
            .pointerInput(Unit) {
                // Sideways reads the chart; up and down still scrolls the page.
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    awaitHorizontalTouchSlopOrCancellation(down.id) { change, _ -> change.consume() }?.let { start ->
                        pick(start.position.x, size.width.toFloat(), 8.dp.toPx())
                        horizontalDrag(start.id) {
                            it.consume()
                            pick(it.position.x, size.width.toFloat(), 8.dp.toPx())
                        }
                    }
                }
            },
    ) {
        val gap = 8.dp.toPx()
        val labelHeight = measurer.measure("0", labelStyle).size.height
        val top = labelHeight / 2f
        val bottom = size.height - labelHeight - 6.dp.toPx()
        fun x(day: Long) = frame.x(axis, day, size.width, gap, bars)
        fun y(value: Double) = bottom - values.position(value) * (bottom - top)

        for (tick in values.ticks) {
            val label = measurer.measure(values.label(tick, format), labelStyle)
            drawLine(palette.chartGrid, Offset(frame.left(gap), y(tick)), Offset(size.width, y(tick)), 1.dp.toPx())
            drawText(label, topLeft = Offset(frame.labels - label.size.width, y(tick) - label.size.height / 2f))
        }
        drawDays(measurer, labelStyle, axis, frame.left(gap), bottom + 6.dp.toPx(), ::x) { day ->
            val date = java.time.LocalDate.ofEpochDay(day).toString()
            if (axis.span > 400) format.monthAndYear(date) else format.dayAndMonth(date)
        }

        val chosen = picked
        if (chosen != null) drawLine(palette.faint, Offset(x(chosen.day), top), Offset(x(chosen.day), bottom), 1.dp.toPx())

        if (bars) {
            val slot = (size.width - frame.left(gap)) / (axis.span + 1)
            val width = (slot * 0.7f).coerceIn(1.5.dp.toPx(), 18.dp.toPx())
            for (p in points) {
                val from = minOf(y(0.0), y(p.value))
                val to = maxOf(y(0.0), y(p.value)).coerceAtLeast(from + 1.dp.toPx())
                val round = CornerRadius(minOf(4.dp.toPx(), width / 2, (to - from) / 2))
                val up = p.value >= 0
                val bar = Path().apply {
                    addRoundRect(
                        RoundRect(
                            Rect(x(p.day) - width / 2, from, x(p.day) + width / 2, to),
                            topLeft = if (up) round else CornerRadius.Zero, topRight = if (up) round else CornerRadius.Zero,
                            bottomLeft = if (up) CornerRadius.Zero else round, bottomRight = if (up) CornerRadius.Zero else round,
                        ),
                    )
                }
                drawPath(bar, palette.chartLine, alpha = if (chosen == null || chosen == p) 1f else 0.55f)
            }
        } else {
            val baseline = points.filter { it.baseline != null }
            for (run in runs(baseline) { it.day }) {
                drawRun(run.map { Offset(x(it.day), y(it.baseline!!)) }) { path ->
                    val dash = PathEffect.dashPathEffect(floatArrayOf(6.dp.toPx(), 4.dp.toPx()))
                    drawPath(path, palette.chartBase, style = Stroke(1.5.dp.toPx(), pathEffect = dash))
                }
            }
            val lines = runs(points) { it.day }
            for (run in lines) {
                drawRun(run.map { Offset(x(it.day), y(it.value)) }) { path ->
                    drawPath(path, palette.chartLine, style = Stroke(2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
                }
            }
            val alone = lines.filter { it.size == 1 }.flatten().toSet()
            for (p in points) {
                val at = Offset(x(p.day), y(p.value))
                when {
                    p.notable -> {
                        drawCircle(surface, 6.dp.toPx(), at)
                        drawCircle(palette.notable, 4.dp.toPx(), at)
                    }
                    points.size <= 40 || p in alone -> drawCircle(palette.chartLine, 2.5.dp.toPx(), at)
                }
            }
            if (chosen != null) {
                val at = Offset(x(chosen.day), y(chosen.value))
                drawCircle(surface, 7.dp.toPx(), at)
                drawCircle(if (chosen.notable) palette.notable else palette.chartLine, 5.dp.toPx(), at)
            }
        }
    }

    val (title, details) = readout(picked ?: points.last())
    FlowRow(Modifier.fillMaxWidth().padding(top = 6.dp).semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(title, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
        Text(details, style = MaterialTheme.typography.bodyMedium, color = palette.muted)
    }
}

private class ChartFrame(val labels: Float) {
    fun left(gap: Float) = labels + gap

    /** Half a mark of room at both ends, so the first and the last are whole. */
    fun x(axis: DayAxis, day: Long, width: Float, gap: Float, bars: Boolean): Float {
        val room = width - left(gap)
        val inset = if (bars) (room / (axis.span + 1) / 2).coerceIn(gap / 2, gap * 1.2f) else gap * 0.75f
        return left(gap) + inset + axis.position(day) * (room - 2 * inset)
    }
}

/** Dates under the plot: as many as fit, and none cut off. */
private fun DrawScope.drawDays(
    measurer: TextMeasurer, style: TextStyle, axis: DayAxis, left: Float, top: Float, x: (Long) -> Float, text: (Long) -> String,
) {
    val widest = measurer.measure(text(axis.last), style).size.width + 28.dp.toPx()
    val count = ((size.width - left) / widest).toInt().coerceIn(1, 6)
    var end = Float.NEGATIVE_INFINITY
    for (day in axis.labels(count)) {
        val label = measurer.measure(text(day), style)
        val at = (x(day) - label.size.width / 2f).coerceIn(left.coerceAtMost(size.width - label.size.width), size.width - label.size.width)
        if (at < end + 8.dp.toPx()) continue
        drawText(label, topLeft = Offset(at, top))
        end = at + label.size.width
    }
}

private fun drawRun(points: List<Offset>, draw: (Path) -> Unit) {
    if (points.size < 2) return
    draw(Path().apply { points.forEachIndexed { i, p -> if (i == 0) moveTo(p.x, p.y) else lineTo(p.x, p.y) } })
}

@Composable
fun SeriesLegend() {
    val palette = LocalPalette.current
    FlowRow(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        LegendEntry("Daily value") { drawLine(palette.chartLine, Offset(0f, center.y), Offset(size.width, center.y), 2.dp.toPx()) }
        LegendEntry("28-day baseline") {
            val dash = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 3.dp.toPx()))
            drawLine(palette.chartBase, Offset(0f, center.y), Offset(size.width, center.y), 1.5.dp.toPx(), pathEffect = dash)
        }
        LegendEntry("2 SD or more from baseline") { drawCircle(palette.notable, 4.dp.toPx()) }
    }
}

@Composable
private fun LegendEntry(text: String, mark: DrawScope.() -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Canvas(Modifier.size(width = 18.dp, height = 10.dp)) { mark() }
        Muted(text)
    }
}

/** Names with amounts, largest first, each with a bar against the largest. */
@Composable
fun AmountBars(rows: List<Pair<String, Double>>, amount: (Double) -> String) {
    val palette = LocalPalette.current
    val most = rows.maxOfOrNull { it.second } ?: return
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        for ((name, value) in rows) {
            Column(Modifier.semantics(mergeDescendants = true) {}) {
                FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text(name, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(end = 12.dp))
                    Text(amount(value), style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
                }
                Canvas(Modifier.fillMaxWidth().padding(top = 4.dp).height(8.dp)) {
                    val round = CornerRadius(4.dp.toPx())
                    drawRoundRect(palette.chartGrid, cornerRadius = round)
                    drawRoundRect(palette.transaction, size = size.copy(width = size.width * (value / most).toFloat()), cornerRadius = round)
                }
            }
        }
    }
}
