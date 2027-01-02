package app.mirrorself.android.core

import java.time.LocalDate
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlinx.serialization.json.JsonElement

/** One day, week or month of a series. */
data class ChartPoint(val day: Long, val value: Double, val baseline: Double? = null, val z: Double? = null, val samples: Int? = null) {
    /** At least 2 SD from the metric's own baseline, as the home computed it. */
    val notable: Boolean get() = z != null && abs(z) >= 2

    val date: String get() = LocalDate.ofEpochDay(day).toString()

    companion object {
        /** Baseline and z belong to single days; a week or a month has none. */
        fun list(points: JsonElement?, daily: Boolean): List<ChartPoint> = points.items.mapNotNull { p ->
            ChartPoint(
                day = Format.parseDay(p["period"].str)?.toEpochDay() ?: return@mapNotNull null,
                value = p["value"].num ?: return@mapNotNull null,
                baseline = if (daily) p["baseline_28d"].num else null,
                z = if (daily) p["z"].num else null,
                samples = p["n_samples"].int,
            )
        }.sortedBy { it.day }
    }
}

/** The value axis: round numbers that hold every point. */
class ValueAxis private constructor(val ticks: List<Double>, val inHours: Boolean) {
    val low: Double get() = ticks.first()
    val high: Double get() = ticks.last()

    /** 0 at the bottom, 1 at the top. */
    fun position(value: Double): Float = ((value - low) / (high - low)).toFloat()

    fun label(tick: Double, format: Format): String =
        if (inHours) "${format.number(tick / 60, 1)}h" else format.number(tick)

    companion object {
        fun of(points: List<ChartPoint>, bars: Boolean, unit: String?): ValueAxis {
            val values = points.flatMap { listOfNotNull(it.value, it.baseline) }
            var low = values.minOrNull() ?: 0.0
            var high = values.maxOrNull() ?: 1.0
            if (bars) {
                low = minOf(0.0, low)
                high = maxOf(0.0, high)
            } else {
                val pad = ((high - low) * 0.08).takeIf { it > 0 } ?: 1.0
                low -= pad
                high += pad
            }
            // Minutes of two hours and more get ticks on whole hours.
            val inHours = unit == "min" && max(abs(low), abs(high)) >= 120
            val ticks = if (inHours) niceTicks(low / 60, high / 60).map { it * 60 } else niceTicks(low, high)
            return ValueAxis(ticks, inHours)
        }

        fun niceTicks(low: Double, high: Double, count: Int = 4): List<Double> {
            val (from, to) = if (low == high) low - 1 to high + 1 else low to high
            val rough = (to - from) / count
            val size = 10.0.pow(floor(log10(rough)))
            val step = listOf(1.0, 2.0, 2.5, 5.0, 10.0).map { it * size }.firstOrNull { it >= rough } ?: rough
            val first = floor(from / step).roundToInt()
            val last = ceil(to / step).roundToInt()
            return (first..last).map { it * step }
        }
    }
}

/** The days under a chart, shared by charts that stand below each other. */
data class DayAxis(val first: Long, val last: Long) {
    val span: Long get() = max(1, last - first)

    fun position(day: Long): Float = (day - first).toFloat() / span

    /** At most [count] days, evenly apart. */
    fun labels(count: Int): List<Long> {
        val step = max(1, ceil(span.toDouble() / max(1, count)).toLong())
        return (first..last step step).toList()
    }

    companion object {
        fun of(series: List<List<ChartPoint>>): DayAxis? {
            val days = series.flatten().map { it.day }
            return if (days.isEmpty()) null else DayAxis(days.min(), days.max())
        }
    }
}

/** Splits a line where more than a week has no data, so a gap looks like one. */
fun <T> runs(points: List<T>, maxGap: Long = 7, day: (T) -> Long): List<List<T>> {
    val out = mutableListOf<MutableList<T>>()
    for (p in points) {
        val current = out.lastOrNull()
        if (current != null && day(p) - day(current.last()) <= maxGap) current += p else out += mutableListOf(p)
    }
    return out
}
