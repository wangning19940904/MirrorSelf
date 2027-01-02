package app.mirrorself.android.core

import java.math.BigDecimal
import java.math.RoundingMode
import java.text.NumberFormat
import java.time.DateTimeException
import java.time.Instant
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.abs
import kotlin.math.roundToLong
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

/**
 * How values read, by the rules of the web console. [pattern] turns a
 * skeleton such as `yMMMd` into the order the phone's region uses.
 */
class Format(
    private val locale: Locale,
    private val zone: ZoneId,
    private val pattern: (String) -> String,
    use24Hours: Boolean,
) {
    private val clock = if (use24Hours) "Hm" else "hm"
    private val formatters = mutableMapOf<String, DateTimeFormatter>()

    fun number(value: Double?, digits: Int? = null): String {
        if (value == null || !value.isFinite()) return "–"
        val most = digits ?: if (abs(value) >= 1000) 0 else if (abs(value) >= 100) 1 else 2
        return NumberFormat.getNumberInstance(locale).apply {
            minimumFractionDigits = 0
            maximumFractionDigits = most
            roundingMode = RoundingMode.HALF_UP
        }.format(value)
    }

    fun duration(minutes: Double): String {
        val total = minutes.roundToLong()
        return if (abs(total) >= 60) "%dh %02dm".format(Locale.ROOT, total / 60, abs(total % 60)) else "$total min"
    }

    /** A value with its unit; minutes of 60 and over read as hours. */
    fun value(value: Double?, unit: String?): String = when {
        value == null -> "–"
        unit == "min" && abs(value) >= 60 -> duration(value)
        else -> "${number(value)} ${unit(unit)}".trim()
    }

    fun money(amount: BigDecimal?, currency: String?): String {
        if (amount == null) return "–"
        val symbol = if (currency == "CNY") "¥" else if (currency.isNullOrEmpty()) "" else "$currency "
        val digits = NumberFormat.getNumberInstance(locale).apply {
            minimumFractionDigits = 2
            maximumFractionDigits = 2
            roundingMode = RoundingMode.HALF_UP
        }.format(amount.abs())
        return "${if (amount.signum() < 0) "−" else ""}$symbol$digits"
    }

    /** A day from `2026-03-18` or a longer stamp that starts with one. */
    fun date(day: String?): String = day(day, "yMMMd")

    fun dayAndMonth(day: String?): String = day(day, "MMMd")

    fun monthAndYear(day: String?): String = day(day, "yMMM")

    fun longDay(day: String?): String = day(day, "yMMMEd")

    fun range(first: String?, last: String?): String = when {
        first == null || last == null -> "–"
        first == last -> date(first)
        else -> "${date(first)} – ${date(last)}"
    }

    /** The time of day on this phone, or nothing if [stamp] has none. */
    fun time(stamp: String?): String = instant(stamp)?.atZone(zone)?.format(formatter(clock)).orEmpty()

    /**
     * The time of day, if it belongs to [day] on this phone. Something from
     * another time zone keeps its own date, and this phone's time beside that
     * date would name a moment that never was.
     */
    fun timeOn(day: String?, stamp: String?): String =
        if (instant(stamp)?.atZone(zone)?.toLocalDate() == parseDay(day)) time(stamp) else ""

    fun stamp(stamp: String?): String =
        instant(stamp)?.atZone(zone)?.let { "${it.format(formatter("yMMMd"))}, ${it.format(formatter(clock))}" } ?: stamp ?: "–"

    private fun day(day: String?, skeleton: String): String = parseDay(day)?.format(formatter(skeleton)) ?: "–"

    private fun formatter(skeleton: String) =
        formatters.getOrPut(skeleton) { DateTimeFormatter.ofPattern(pattern(skeleton), locale) }

    fun z(z: Double?): String {
        if (z == null) return ""
        // Less than a twentieth either way is zero, and zero has no sign.
        val tenths = (z * 10).roundToLong()
        return "z ${if (tenths > 0) "+" else ""}${number(tenths / 10.0, 1)}"
    }

    /** One field of a timeline entry, or null if there is nothing to show. */
    fun detail(value: JsonElement?): String? = when (value) {
        is JsonArray -> value.joinToString(", ") { named(it) ?: it.str ?: it.toString() }
        is JsonObject -> named(value) ?: value.toString()
        else -> if (value.str == null) null else if (isNumber(value)) number(value.num) else value.str
    }?.takeIf { it.isNotEmpty() }

    private fun named(value: JsonElement) = value["name"].str ?: value["display_name"].str

    private fun isNumber(value: JsonElement?) =
        value is kotlinx.serialization.json.JsonPrimitive && !value.isString && value.num != null

    companion object {
        private val UNITS = mapOf(
            "/min" to "bpm", "{steps}" to "steps", "u[IU]/mL" to "µIU/mL", "10*9/L" to "×10⁹/L", "10*12/L" to "×10¹²/L",
            "mL/min/{1.73_m2}" to "mL/min/1.73m²", "{count}" to "", "mL/(kg.min)" to "mL/kg·min",
        )

        fun unit(unit: String?): String = UNITS[unit] ?: unit.orEmpty()

        /**
         * A lab value as the report prints it: 4.20, which as a number is
         * 4.2. One without printed text, such as a value corrected in review,
         * is never rounded, since 1.015 and 1.02 are different results, and
         * has a point and no grouping whatever the phone's region: the range
         * beside it is text from the report.
         */
        fun lab(record: JsonElement?): String {
            val value = record["value"].decimal ?: return record["value_text"].str ?: "–"
            val shown = record["value_as_printed"].str?.takeIf { it.isNotEmpty() } ?: plain(value)
            return "$shown ${unit(record["unit"].str)}".trim()
        }

        /** All digits that say something, and no exponent. */
        fun plain(value: BigDecimal): String =
            if (value.signum() == 0) "0" else value.stripTrailingZeros().toPlainString()

        fun parseDay(day: String?): LocalDate? = try {
            day?.takeIf { it.length >= 10 }?.let { LocalDate.parse(it.take(10)) }
        } catch (_: DateTimeException) {
            null
        }

        private fun instant(stamp: String?): Instant? = try {
            stamp?.let { OffsetDateTime.parse(it).toInstant() }
        } catch (_: DateTimeException) {
            null
        }

        /** `metric_deviation` reads "Metric deviation". */
        fun label(name: String): String = name.replace('_', ' ').replaceFirstChar { it.uppercase(Locale.ROOT) }

        fun count(n: Int, one: String, many: String = "${one}s"): String = "$n ${if (n == 1) one else many}"

        /**
         * Text from a document arrives as `{notice, content}` between
         * delimiters that are meant for agents.
         */
        fun plainText(value: JsonElement?): String =
            value["content"].str?.replace(DELIMITER, "")?.trim() ?: value.str.orEmpty()

        private val DELIMITER = Regex("</?untrusted-document-text>\\n?")
    }
}

/** What a number typed into *Review* has to look like. */
fun parseLabInput(typed: String): BigDecimal? =
    typed.trim().takeIf { Regex("[+-]?\\d{1,20}(\\.\\d{1,20})?").matches(it) }?.toBigDecimalOrNull()
