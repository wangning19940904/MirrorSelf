package app.mirrorself.android.core

import java.math.BigDecimal
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

// The REST API is the contract: a screen reads the fields it shows and ignores
// the rest, so a field that is missing, null or of another kind reads as null.

fun parseJson(text: String): JsonElement? = try {
    Json.parseToJsonElement(text)
} catch (_: SerializationException) {
    null
}

operator fun JsonElement?.get(key: String): JsonElement? = (this as? JsonObject)?.get(key)?.takeIf { it !is JsonNull }

operator fun JsonElement?.get(index: Int): JsonElement? = (this as? JsonArray)?.getOrNull(index)?.takeIf { it !is JsonNull }

private val JsonElement?.primitive: JsonPrimitive? get() = (this as? JsonPrimitive)?.takeIf { it !is JsonNull }

/** A string, or a number or true/false as it was written. */
val JsonElement?.str: String? get() = primitive?.content

/** The digits of a number exactly as the home sent them; never through a Double. */
val JsonElement?.decimal: BigDecimal? get() = primitive?.content?.toBigDecimalOrNull()

/** A number, or an amount sent as a decimal string ("12.00"). */
val JsonElement?.num: Double? get() = primitive?.content?.toDoubleOrNull()?.takeIf { it.isFinite() }

val JsonElement?.int: Int? get() = num?.toInt()

val JsonElement?.bool: Boolean get() = primitive?.let { !it.isString && it.content == "true" } ?: false

val JsonElement?.items: List<JsonElement> get() = (this as? JsonArray).orEmpty()

val JsonElement?.strings: List<String> get() = items.mapNotNull { it.str }

val JsonElement?.fields: Map<String, JsonElement> get() = (this as? JsonObject).orEmpty()
