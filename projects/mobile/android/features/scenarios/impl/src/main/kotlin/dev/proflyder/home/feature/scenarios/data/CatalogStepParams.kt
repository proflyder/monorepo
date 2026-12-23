package dev.proflyder.home.feature.scenarios.data

import dev.proflyder.home.core.model.LightParams
import dev.proflyder.home.core.model.LocalJson
import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.descriptors.elementNames
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject

internal object CatalogStepParams {
    const val EMPTY = "{}"

    private val COLOR_KEYS = setOf("hue", "saturation")

    fun speak(text: String, base: String): String = merge(base, SpeakParams.serializer(), SpeakParams(text))

    fun speakText(raw: String): String = decode(raw, SpeakParams.serializer())?.text.orEmpty()

    fun light(params: LightParams, base: String): String {
        val replaced = if (params.kelvin == null) emptySet() else COLOR_KEYS
        return merge(base, LightParamsWire.serializer(), params.toWire(), replaced)
    }

    fun lightParams(raw: String): LightParams = decode(raw, LightParamsWire.serializer())?.toModel() ?: LightParams()

    fun hasColor(raw: String): Boolean = COLOR_KEYS.any { it in entries(raw) }

    fun volume(level: Int, base: String): String = merge(base, VolumeParams.serializer(), VolumeParams(level))

    fun volumeLevel(raw: String): Int? = decode(raw, VolumeParams.serializer())?.level

    private fun <T> merge(base: String, serializer: KSerializer<T>, value: T, replaced: Set<String> = emptySet()): String {
        val owned = serializer.descriptor.elementNames.toSet() + replaced
        val kept = entries(base).filterKeys { it !in owned }
        return JsonObject(kept + LocalJson.encodeToJsonElement(serializer, value).jsonObject).toString()
    }

    private fun entries(raw: String): JsonObject =
        runCatching { LocalJson.parseToJsonElement(raw.ifBlank { EMPTY }).jsonObject }.getOrDefault(JsonObject(emptyMap()))

    private fun <T> decode(raw: String, serializer: KSerializer<T>): T? =
        runCatching { LocalJson.decodeFromString(serializer, raw.ifBlank { EMPTY }) }.getOrNull()

    @Serializable
    private data class SpeakParams(val text: String = "")

    @Serializable
    private data class VolumeParams(val level: Int? = null)

    @Serializable
    private data class LightParamsWire(
        val brightness: Int? = null,
        val kelvin: Int? = null,
        val effect: String? = null,
        @SerialName("transition") val transitionSeconds: Double? = null,
    )

    private fun LightParams.toWire() = LightParamsWire(brightnessPct, kelvin, effect, transitionSeconds)

    private fun LightParamsWire.toModel() = LightParams(
        brightnessPct = brightness,
        kelvin = kelvin,
        effect = effect?.takeIf { it.isNotBlank() },
        transitionSeconds = transitionSeconds,
    )
}
