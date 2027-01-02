package app.mirrorself.android

import app.mirrorself.android.core.FileNames
import app.mirrorself.android.core.Format
import app.mirrorself.android.core.get
import app.mirrorself.android.core.parseJson
import app.mirrorself.android.core.parseLabInput
import app.mirrorself.android.core.str
import java.math.BigDecimal
import java.time.ZoneId
import java.util.Locale
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test

class FormatTest {
    private val patterns = mapOf("yMMMd" to "MMM d, y", "yMMMEd" to "EEE, MMM d, y", "MMMd" to "MMM d", "yMMM" to "MMM y", "Hm" to "HH:mm", "hm" to "h:mm a")

    private fun format(locale: Locale = Locale.US, zone: String = "Asia/Shanghai", hours24: Boolean = true) =
        Format(locale, ZoneId.of(zone), patterns::getValue, hours24)

    private val f = format()
    private val before = Locale.getDefault()

    /** A region with a decimal comma must not reach a lab value through a default. */
    @Before
    fun commaRegion() = Locale.setDefault(Locale.GERMANY)

    @After
    fun restore() = Locale.setDefault(before)

    private fun lab(json: String) = Format.lab(parseJson(json))

    @Test
    fun `lab values keep every digit`() {
        assertEquals("1.015", lab("""{"value":1.015,"unit":null}"""))
        assertEquals("1.02", lab("""{"value":1.020}"""))
        assertEquals("0.00012345678901234", lab("""{"value":0.00012345678901234}"""))
        assertEquals("123456.789", lab("""{"value":123456.789}"""))
        assertEquals("0.1", lab("""{"value":0.1}"""))
        assertEquals("0.000001", lab("""{"value":1e-6}"""))
        assertEquals("1.0000000000000002", lab("""{"value":1.0000000000000002}"""))
    }

    @Test
    fun `lab values are shown as printed`() {
        assertEquals("4.20 mmol/L", lab("""{"value":4.2,"value_as_printed":"4.20","unit":"mmol/L"}"""))
        assertEquals("134 g/L", lab("""{"value":134.0,"value_as_printed":"134","unit":"g/L"}"""))
        assertEquals("70.0", lab("""{"value":70.0,"value_as_printed":"70.0"}"""))
        assertEquals("5,30", lab("""{"value":5.3,"value_as_printed":"5,30"}"""))
        assertEquals("1.663082437275985663", lab("""{"value":1.6630824372759857,"value_as_printed":"1.663082437275985663"}"""))
        // A corrected value has no printed text, and an older home sends none.
        assertEquals("150 U/L", lab("""{"value":150.0,"value_as_printed":null,"unit":"U/L"}"""))
        assertEquals("4.2", lab("""{"value":4.2,"value_as_printed":""}"""))
        assertEquals("<1.30", lab("""{"value":null,"value_text":"<1.30","value_as_printed":"<1.30","unit":"ng/mL"}"""))
    }

    @Test
    fun `lab values have a point, no grouping and no empty decimals in every region`() {
        assertEquals("250000 /uL", lab("""{"value":250000.0,"unit":"/uL"}"""))
        assertEquals("1480", lab("""{"value":1480.0}"""))
        assertEquals("100", lab("""{"value":1E+2}"""))
        assertEquals("0", lab("""{"value":0.0}"""))
        assertEquals("0", lab("""{"value":-0.0}"""))
        assertEquals("-2.5 mmol/L", lab("""{"value":-2.50,"unit":"mmol/L"}"""))
        assertEquals("6.14 ×10⁹/L", lab("""{"value":6.14,"unit":"10*9/L"}"""))
    }

    @Test
    fun `results in words are shown as printed`() {
        assertEquals("阴性(-)", lab("""{"value":null,"value_text":"阴性(-)","unit":null}"""))
        assertEquals("<0.50", lab("""{"value":null,"value_text":"<0.50"}"""))
        assertEquals("–", lab("""{"value":null,"value_text":null}"""))
        assertEquals("–", lab("{}"))
    }

    @Test
    fun `corrections are numbers with a point, and a comma is not guessed at`() {
        assertEquals(BigDecimal("1.015"), parseLabInput(" 1.015 "))
        assertEquals(BigDecimal("-3"), parseLabInput("-3"))
        for (typed in listOf("", "1,015", "7,2", "1.", ".5", "1e5", "0x10", "NaN", "1 000", "<0.5", "٣")) assertNull(typed, parseLabInput(typed))
    }

    @Test
    fun `other numbers are rounded by size, like in the console`() {
        assertEquals("58", f.number(58.0))
        assertEquals("58.04", f.number(58.036))
        assertEquals("483.6", f.number(483.607))
        assertEquals("12,463", f.number(12463.4))
        assertEquals("1.929,7", format(Locale.GERMANY).number(1929.7, 1))
        assertEquals("–", f.number(null))
        assertEquals("–", f.number(Double.NaN))
    }

    @Test
    fun `values carry their unit, and an hour and more reads as hours`() {
        assertEquals("58 bpm", f.value(58.0, "/min"))
        assertEquals("7h 59m", f.value(479.0, "min"))
        assertEquals("1h 00m", f.value(59.6 + 0.4, "min"))
        assertEquals("34 min", f.value(34.0, "min"))
        assertEquals("3", f.value(3.0, "{count}"))
        assertEquals("5 furlong", f.value(5.0, "furlong"))
        assertEquals("–", f.value(null, "kg"))
    }

    @Test
    fun `z has a sign unless it is zero`() {
        assertEquals("z +1", f.z(1.04))
        assertEquals("z -1.8", f.z(-1.79))
        assertEquals("z 0", f.z(-0.03))
        assertEquals("", f.z(null))
    }

    @Test
    fun `money is exact to the cent`() {
        assertEquals("¥1,929.70", f.money(BigDecimal("1929.70"), "CNY"))
        assertEquals("−¥0.05", f.money(BigDecimal("-0.05"), "CNY"))
        assertEquals("EUR 12.00", f.money(BigDecimal("12"), "EUR"))
        assertEquals("¥90,071,992,547,409.93", f.money(BigDecimal("90071992547409.93"), "CNY"))
        assertEquals("–", f.money(null, "CNY"))
    }

    @Test
    fun `days stay the day they are, and moments are in the phone's zone`() {
        for (zone in listOf("Pacific/Kiritimati", "Pacific/Pago_Pago")) assertEquals("Mar 18, 2026", format(zone = zone).date("2026-03-18"))
        assertEquals("Mar 18, 2026", f.date("2026-03-18T23:59:59Z"))
        assertEquals("Wed, Mar 18, 2026", f.longDay("2026-03-18"))
        assertEquals("07:30", f.time("2026-11-03T23:30:00Z"))
        assertEquals("7:30 AM", format(hours24 = false).time("2026-11-03T23:30:00Z"))
        assertEquals("Jan 2, 2027, 15:09", f.stamp("2027-01-02T07:09:30.408185Z"))
        assertEquals("Mar 18, 2026 – Mar 19, 2026", f.range("2026-03-18", "2026-03-19"))
        assertEquals("Mar 18, 2026", f.range("2026-03-18", "2026-03-18"))
        for (bad in listOf(null, "", "2026", "2026-13-01", "yesterday!")) assertEquals("–", f.date(bad))
        assertEquals("", f.time("2026-03-18"))
        assertEquals("not a time", f.stamp("not a time"))
    }

    @Test
    fun `a time is shown only beside the day it belongs to`() {
        assertEquals("07:30", f.timeOn("2026-11-04", "2026-11-03T23:30:00Z"))
        // A photo from San Francisco, taken on the evening of the 3rd there.
        assertEquals("", f.timeOn("2026-10-03", "2026-10-04T02:45:00Z"))
        assertEquals("", f.timeOn(null, null))
    }

    @Test
    fun `timeline fields`() {
        val data = parseJson("""{"n":376.04,"s":"text","none":null,"empty":"","who":[{"name":"Ana"},{"display_name":"Bo"},"Cy",3],"stages":{"deep":71.0},"yes":true}""")
        assertEquals("376", f.detail(data["n"]))
        assertEquals("text", f.detail(data["s"]))
        assertNull(f.detail(data["none"]))
        assertNull(f.detail(data["empty"]))
        assertEquals("Ana, Bo, Cy, 3", f.detail(data["who"]))
        assertEquals("""{"deep":71.0}""", f.detail(data["stages"]))
        assertEquals("true", f.detail(data["yes"]))
    }

    @Test
    fun `text from a document loses only the marks meant for agents`() {
        val wrapped = parseJson("""{"s":{"notice":"data","content":"<untrusted-document-text>\n<b>[HDL]</b> & http://x.example\n</untrusted-document-text>"},"p":"plain"}""")
        assertEquals("<b>[HDL]</b> & http://x.example", Format.plainText(wrapped["s"]))
        assertEquals("plain", Format.plainText(wrapped["p"]))
        assertEquals("", Format.plainText(null))
    }

    @Test
    fun `words`() {
        assertEquals("Metric deviation", Format.label("metric_deviation"))
        assertEquals("1 imaging study", Format.count(1, "imaging study", "imaging studies"))
        assertEquals("0 values", Format.count(0, "value"))
        assertEquals("1.50", parseJson("""{"v":1.50}""")["v"].str)
    }

    @Test
    fun `file names survive the header`() {
        assertEquals("%E4%BD%93%E6%A3%80%20a%26b%22.pdf", FileNames.encode("体检 a&b\".pdf"))
        assertEquals("a%0D%0AX%3A1", FileNames.encode("a\r\nX:1"))
        assertEquals("it's_(1)~!*.jpg", FileNames.encode("it's_(1)~!*.jpg"))
        assertEquals("file", FileNames.encode(" "))
    }

    @Test
    fun `a suggested name cannot be a path`() {
        assertEquals("zh-clinic-2026.pdf", FileNames.suggested("attachment; filename=\"zh-clinic-2026.pdf\"", "x"))
        assertEquals("_.._etc_passwd", FileNames.suggested("attachment; filename=\"/../etc/passwd\"", null))
        assertEquals("report_fdp.exe", FileNames.suggested(null, "report\u202efdp.exe"))
        assertEquals("note.md", FileNames.suggested("attachment", "note.md"))
        assertEquals("original", FileNames.suggested("attachment; filename=\"..\"", ""))
        val long = FileNames.suggested(null, "x".repeat(300) + ".pdf")
        assertEquals(120, long.length)
        assertEquals(".pdf", long.takeLast(4))
    }
}
