package dev.proflyder.home.feature.alarms

import dev.proflyder.home.core.model.RepeatKind
import java.time.LocalDate

data class AlarmEditorDraft(
    val existingId: String? = null,
    val existingRevision: Long? = null,
    val label: String = "",
    val hour: Int,
    val minute: Int,
    val repeat: RepeatKind = RepeatKind.ONCE,
    val weekdays: List<Int> = emptyList(),
    val enabled: Boolean = true,
    val onceDate: LocalDate? = null,
    val datePicked: Boolean = false,
)

object AlarmEditorDraftCodec {
    private const val KEY_EXISTING_ID = "alarm_existing_id"
    private const val KEY_EXISTING_REVISION = "alarm_existing_revision"
    private const val KEY_LABEL = "alarm_label"
    private const val KEY_HOUR = "alarm_hour"
    private const val KEY_MINUTE = "alarm_minute"
    private const val KEY_REPEAT = "alarm_repeat"
    private const val KEY_WEEKDAYS = "alarm_weekdays"
    private const val KEY_ENABLED = "alarm_enabled"
    private const val KEY_ONCE_DATE = "alarm_once_date"
    private const val KEY_DATE_PICKED = "alarm_date_picked"

    fun toMap(draft: AlarmEditorDraft): Map<String, Any?> = mapOf(
        KEY_EXISTING_ID to draft.existingId,
        KEY_EXISTING_REVISION to draft.existingRevision,
        KEY_LABEL to draft.label,
        KEY_HOUR to draft.hour,
        KEY_MINUTE to draft.minute,
        KEY_REPEAT to draft.repeat.name,
        KEY_WEEKDAYS to ArrayList(draft.weekdays),
        KEY_ENABLED to draft.enabled,
        KEY_ONCE_DATE to draft.onceDate?.toString(),
        KEY_DATE_PICKED to draft.datePicked,
    )

    fun fromMap(values: Map<String, Any?>): AlarmEditorDraft? {
        if (values.isEmpty()) return null
        val hour = (values[KEY_HOUR] as? Number)?.toInt() ?: return null
        val minute = (values[KEY_MINUTE] as? Number)?.toInt() ?: return null
        if (hour !in 0..23 || minute !in 0..59) return null
        val repeat = (values[KEY_REPEAT] as? String)
            ?.let { name -> RepeatKind.entries.firstOrNull { it.name == name } }
            ?: return null
        val weekdays = (values[KEY_WEEKDAYS] as? Collection<*>)
            ?.mapNotNull { (it as? Number)?.toInt() }
            ?.filter { it in 1..7 }
            ?: emptyList()
        val onceDate = (values[KEY_ONCE_DATE] as? String)
            ?.let { runCatching { LocalDate.parse(it) }.getOrNull() }
        return AlarmEditorDraft(
            existingId = values[KEY_EXISTING_ID] as? String,
            existingRevision = (values[KEY_EXISTING_REVISION] as? Number)?.toLong(),
            label = values[KEY_LABEL] as? String ?: "",
            hour = hour,
            minute = minute,
            repeat = repeat,
            weekdays = weekdays,
            enabled = values[KEY_ENABLED] as? Boolean ?: true,
            onceDate = onceDate,
            datePicked = values[KEY_DATE_PICKED] as? Boolean ?: true,
        )
    }
}

enum class AlarmEditorCompletion {
    SAVED,
}
