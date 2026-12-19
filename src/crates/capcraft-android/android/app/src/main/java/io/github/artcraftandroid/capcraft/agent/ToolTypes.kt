package io.github.artcraftandroid.capcraft.agent

import kotlin.math.abs
import kotlin.math.floor
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull

/** One piece of a tool's answer: words, or a picture as base64 text. */
sealed interface ToolPart {
    data class Text(val text: String) : ToolPart
    data class Image(val base64: String, val mimeType: String) : ToolPart
}

/** What a tool hands back, whichever door (USB or cloud link) it was asked through. */
class ToolResult(val parts: List<ToolPart>, val isError: Boolean = false) {
    companion object {
        fun text(text: String) = ToolResult(listOf(ToolPart.Text(text)))
        fun json(value: JsonElement) = text(value.toString())
        fun error(text: String) = ToolResult(listOf(ToolPart.Text(text)), isError = true)
    }
}

/** A refusal the assistant should read and act on: the message is written for it. */
class ToolFailure(message: String) : Exception(message)

/** A tool's arguments, read with clear complaints when one is missing or the wrong kind. */
class Args(private val json: JsonObject) {
    private fun primitive(key: String): JsonPrimitive? {
        val value = json[key]
        if (value == null || value is JsonNull) return null
        return value as? JsonPrimitive ?: throw ToolFailure("\"$key\" has the wrong kind of value.")
    }

    fun text(key: String): String = optText(key) ?: throw ToolFailure("\"$key\" is required.")

    fun optText(key: String): String? {
        val value = primitive(key) ?: return null
        if (!value.isString) throw ToolFailure("\"$key\" must be text.")
        return value.content
    }

    fun number(key: String): Double = optNumber(key) ?: throw ToolFailure("\"$key\" is required.")

    fun optNumber(key: String): Double? {
        val value = primitive(key) ?: return null
        val number = if (value.isString) null else value.doubleOrNull
        if (number == null || number.isNaN() || number.isInfinite()) throw ToolFailure("\"$key\" must be a number.")
        return number
    }

    fun optInt(key: String): Int? {
        val number = optNumber(key) ?: return null
        if (number != floor(number) || abs(number) > Int.MAX_VALUE) throw ToolFailure("\"$key\" must be a whole number.")
        return number.toInt()
    }

    fun optBool(key: String): Boolean? {
        val value = primitive(key) ?: return null
        if (value.isString) throw ToolFailure("\"$key\" must be true or false.")
        return value.booleanOrNull ?: throw ToolFailure("\"$key\" must be true or false.")
    }

    fun texts(key: String): List<String> {
        val array = json[key] as? JsonArray ?: throw ToolFailure("\"$key\" must be a list of text.")
        return array.map { item ->
            (item as? JsonPrimitive)?.takeIf { it.isString }?.content
                ?: throw ToolFailure("\"$key\" must be a list of text.")
        }
    }
}

private const val MICROS = 1_000_000.0
private const val MAX_SECONDS = 360_000.0

/** Microseconds as seconds, to three places: what an assistant reads. */
fun toSeconds(micros: Long): Double = Math.round(micros / MICROS * 1000.0) / 1000.0

/** Seconds as the engine's microseconds, refusing negatives and absurd lengths. */
fun toMicros(seconds: Double, key: String): Long {
    if (seconds < 0.0 || seconds > MAX_SECONDS) throw ToolFailure("\"$key\" must be between 0 and 360000 seconds.")
    return Math.round(seconds * MICROS)
}
