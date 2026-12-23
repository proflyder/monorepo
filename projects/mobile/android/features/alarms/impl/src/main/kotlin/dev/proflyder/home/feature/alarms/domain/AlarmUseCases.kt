package dev.proflyder.home.feature.alarms.domain

import dev.proflyder.home.core.model.Field
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.RepeatKind
import dev.proflyder.home.core.model.Schedule
import dev.proflyder.home.feature.alarms.AlarmDraft
import dev.proflyder.home.feature.alarms.AlarmRepository
import dev.proflyder.home.feature.alarms.AlarmValidation
import dev.proflyder.home.feature.alarms.toAlarmDraft
import dev.proflyder.home.feature.alarms.withDefaultLabel
import dev.zacsweers.metro.Inject
import java.time.LocalDateTime

@Inject class SaveAlarm(
    private val repository: AlarmRepository,
) {
    suspend operator fun invoke(
        existing: Schedule?,
        draft: AlarmDraft,
        idempotencyKey: String,
        defaultLabel: String,
        now: LocalDateTime,
    ): Outcome<Schedule> {
        val resolved = draft.withDefaultLabel(defaultLabel)
        AlarmValidation.validate(resolved, now)?.let { return Outcome.Failure(it) }
        return if (existing == null) {
            repository.create(resolved, idempotencyKey)
        } else {
            repository.update(existing, resolved)
        }
    }
}

@Inject class SnoozeAlarm(
    private val repository: AlarmRepository,
) {
    suspend operator fun invoke(id: String, minutes: Int = DEFAULT_MINUTES): Outcome<Schedule> {
        if (minutes !in 1..MAX_MINUTES) return Outcome.Failure(RemoteFailure.Validation(Field.TIME))
        return repository.snooze(id, minutes)
    }

    companion object {
        const val DEFAULT_MINUTES = 9
        private const val MAX_MINUTES = 1440
    }
}

@Inject class RestoreAlarm(
    private val repository: AlarmRepository,
) {
    suspend operator fun invoke(alarm: Schedule, idempotencyKey: String): Outcome<Schedule> {
        val created = repository.create(alarm.toAlarmDraft(), idempotencyKey)
        if (created !is Outcome.Success || !created.value.fallsBefore(alarm)) return created
        return keepSkips(repository.load(created.value.id), alarm)
    }

    private suspend fun keepSkips(loaded: Outcome<Schedule>, alarm: Schedule): Outcome<Schedule> {
        var result = loaded
        var previousDue = 0L
        while (true) {
            val current = result.getOrNull() ?: return result
            if (!current.fallsBefore(alarm) || current.nextDueUnix <= previousDue) return result
            previousDue = current.nextDueUnix
            result = repository.skipNextOccurrence(current.id)
        }
    }

    private fun Schedule.fallsBefore(alarm: Schedule): Boolean =
        repeat != RepeatKind.ONCE && enabled && nextDueUnix in 1 until alarm.nextDueUnix
}
