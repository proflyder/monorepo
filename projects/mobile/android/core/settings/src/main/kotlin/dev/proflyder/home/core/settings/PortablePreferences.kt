package dev.proflyder.home.core.settings

import androidx.datastore.preferences.core.MutablePreferences
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.doublePreferencesKey
import androidx.datastore.preferences.core.floatPreferencesKey
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.core.longPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.core.stringSetPreferencesKey
import org.json.JSONArray
import org.json.JSONObject

object PortablePreferences {
    const val FORMAT = "dev.proflyder.home.settings"
    const val VERSION = 1

    val deviceBound: Set<String> = setOf(
        "nodes_next_host",
        "nodes_records",
        "push_token",
        "push_registered_at",
        "push_registered_app_version",
        "push_registered_server",
        "update_last_check_wall_millis",
    )

    fun encode(preferences: Preferences, sealed: Set<String>): String {
        val values = JSONObject()
        preferences.asMap()
            .filterKeys { it.name !in sealed && it.name !in deviceBound }
            .forEach { (key, value) -> typed(value)?.let { values.put(key.name, it) } }
        return JSONObject()
            .put(FIELD_FORMAT, FORMAT)
            .put(FIELD_VERSION, VERSION)
            .put(FIELD_VALUES, values)
            .toString()
    }

    fun decode(text: String, sealed: Set<String>): Map<String, PortableValue>? =
        runCatching { parse(text, sealed) }.getOrNull()

    private fun parse(text: String, sealed: Set<String>): Map<String, PortableValue> {
        val root = JSONObject(text)
        require(root.optString(FIELD_FORMAT) == FORMAT)
        require(root.optInt(FIELD_VERSION) in 1..VERSION)
        val values = root.getJSONObject(FIELD_VALUES)
        return values.keys().asSequence()
            .filter { it !in sealed && it !in deviceBound }
            .mapNotNull { name -> PortableValue.of(values.getJSONObject(name))?.let { name to it } }
            .toMap()
    }

    fun apply(target: MutablePreferences, values: Map<String, PortableValue>) {
        values.forEach { (name, value) -> value.writeTo(target, name) }
    }

    private fun typed(value: Any): JSONObject? = when (value) {
        is String -> entry(TYPE_STRING, value)
        is Boolean -> entry(TYPE_BOOLEAN, value)
        is Int -> entry(TYPE_INT, value)
        is Long -> entry(TYPE_LONG, value)
        is Float -> entry(TYPE_FLOAT, value.toDouble())
        is Double -> entry(TYPE_DOUBLE, value)
        is Set<*> -> entry(TYPE_STRING_SET, JSONArray(value.filterIsInstance<String>()))
        else -> null
    }

    private fun entry(type: String, value: Any): JSONObject = JSONObject().put(FIELD_TYPE, type).put(FIELD_VALUE, value)

    internal const val TYPE_STRING = "string"
    internal const val TYPE_BOOLEAN = "boolean"
    internal const val TYPE_INT = "int"
    internal const val TYPE_LONG = "long"
    internal const val TYPE_FLOAT = "float"
    internal const val TYPE_DOUBLE = "double"
    internal const val TYPE_STRING_SET = "string_set"
    internal const val FIELD_TYPE = "type"
    internal const val FIELD_VALUE = "value"
    private const val FIELD_FORMAT = "format"
    private const val FIELD_VERSION = "version"
    private const val FIELD_VALUES = "values"
}

sealed interface PortableValue {
    fun writeTo(target: MutablePreferences, name: String)

    data class Text(val value: String) : PortableValue {
        override fun writeTo(target: MutablePreferences, name: String) {
            target[stringPreferencesKey(name)] = value
        }
    }

    data class Flag(val value: Boolean) : PortableValue {
        override fun writeTo(target: MutablePreferences, name: String) {
            target[booleanPreferencesKey(name)] = value
        }
    }

    data class Whole(val value: Int) : PortableValue {
        override fun writeTo(target: MutablePreferences, name: String) {
            target[intPreferencesKey(name)] = value
        }
    }

    data class Long64(val value: Long) : PortableValue {
        override fun writeTo(target: MutablePreferences, name: String) {
            target[longPreferencesKey(name)] = value
        }
    }

    data class Real(val value: Float) : PortableValue {
        override fun writeTo(target: MutablePreferences, name: String) {
            target[floatPreferencesKey(name)] = value
        }
    }

    data class Real64(val value: Double) : PortableValue {
        override fun writeTo(target: MutablePreferences, name: String) {
            target[doublePreferencesKey(name)] = value
        }
    }

    data class TextSet(val value: Set<String>) : PortableValue {
        override fun writeTo(target: MutablePreferences, name: String) {
            target[stringSetPreferencesKey(name)] = value
        }
    }

    companion object {
        fun of(entry: JSONObject): PortableValue? = when (entry.optString(PortablePreferences.FIELD_TYPE)) {
            PortablePreferences.TYPE_STRING -> Text(entry.getString(PortablePreferences.FIELD_VALUE))
            PortablePreferences.TYPE_BOOLEAN -> Flag(entry.getBoolean(PortablePreferences.FIELD_VALUE))
            PortablePreferences.TYPE_INT -> Whole(entry.getInt(PortablePreferences.FIELD_VALUE))
            PortablePreferences.TYPE_LONG -> Long64(entry.getLong(PortablePreferences.FIELD_VALUE))
            PortablePreferences.TYPE_FLOAT -> Real(entry.getDouble(PortablePreferences.FIELD_VALUE).toFloat())
            PortablePreferences.TYPE_DOUBLE -> Real64(entry.getDouble(PortablePreferences.FIELD_VALUE))
            PortablePreferences.TYPE_STRING_SET -> TextSet(stringsOf(entry.getJSONArray(PortablePreferences.FIELD_VALUE)))
            else -> null
        }

        private fun stringsOf(array: JSONArray): Set<String> = (0 until array.length()).map(array::getString).toSet()
    }
}
