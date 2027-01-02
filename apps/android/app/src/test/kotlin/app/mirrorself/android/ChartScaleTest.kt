package app.mirrorself.android

import app.mirrorself.android.core.ChartPoint
import app.mirrorself.android.core.DayAxis
import app.mirrorself.android.core.ValueAxis
import app.mirrorself.android.core.parseJson
import app.mirrorself.android.core.runs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ChartScaleTest {
    private fun points(vararg values: Double) = values.mapIndexed { i, v -> ChartPoint(i.toLong(), v) }

    @Test
    fun `ticks are round and hold every value`() {
        for (values in listOf(doubleArrayOf(56.0, 67.0), doubleArrayOf(0.001, 0.0042), doubleArrayOf(-3.0, 12000.0), doubleArrayOf(5.0), doubleArrayOf(0.0, 0.0), doubleArrayOf(1e9, 3e9))) {
            for (bars in listOf(true, false)) {
                val axis = ValueAxis.of(points(*values), bars, null)
                assertTrue("${values.toList()} $bars ${axis.ticks}", axis.ticks.size in 2..8)
                for (v in values) assertTrue("${values.toList()} ${axis.ticks}", axis.position(v) in 0f..1f)
            }
        }
        assertEquals(listOf(55.0, 60.0, 65.0, 70.0), ValueAxis.of(points(56.0, 67.0), false, "/min").ticks)
    }

    @Test
    fun `bars start at zero and a line counts its baseline`() {
        assertEquals(0.0, ValueAxis.of(points(400.0, 410.0), true, null).low, 0.0)
        val line = ValueAxis.of(listOf(ChartPoint(0, 60.0, baseline = 90.0)), false, null)
        assertTrue(line.high >= 90)
    }

    @Test
    fun `two hours and more are marked on whole hours`() {
        val sleep = ValueAxis.of(points(300.0, 520.0), false, "min")
        assertTrue(sleep.inHours)
        assertTrue(sleep.ticks.all { it % 60 == 0.0 || it % 30 == 0.0 })
        assertFalse(ValueAxis.of(points(20.0, 50.0), false, "min").inHours)
    }

    @Test
    fun `points are read in order, and what has no value is left out`() {
        val json = parseJson("""[{"period":"2026-10-05","value":60.0,"baseline_28d":59.8,"z":-2.0,"n_samples":1},{"period":"2026-10-04","value":58},{"period":"2026-10-06","value":null},{"period":"?","value":1}]""")
        val daily = ChartPoint.list(json, daily = true)
        assertEquals(listOf("2026-10-04", "2026-10-05"), daily.map { it.date })
        assertTrue(daily[1].notable)
        assertFalse(daily[0].notable)
        val weekly = ChartPoint.list(json, daily = false)
        assertNull(weekly[1].baseline)
        assertFalse(weekly[1].notable)
    }

    @Test
    fun `a line breaks where more than a week is missing`() {
        assertEquals(listOf(listOf(1L, 2L, 9L), listOf(17L)), runs(listOf(1L, 2L, 9L, 17L)) { it })
        assertEquals(emptyList<List<Long>>(), runs(emptyList<Long>()) { it })
    }

    @Test
    fun `charts below each other share their days`() {
        val axis = DayAxis.of(listOf(points(1.0, 2.0), listOf(ChartPoint(30, 1.0))))!!
        assertEquals(DayAxis(0, 30), axis)
        assertEquals(0.5f, axis.position(15), 0.001f)
        assertTrue(axis.labels(6).size <= 7)
        assertEquals(listOf(4L), DayAxis(4, 4).labels(6))
        assertNull(DayAxis.of(listOf(emptyList())))
    }
}
