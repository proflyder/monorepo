package dev.proflyder.home.feature.alarms.presentation

import dev.proflyder.home.core.model.RepeatKind
import dev.proflyder.home.feature.alarms.AlarmEditorDraft
import dev.proflyder.home.feature.alarms.AlarmEditorDraftCodec
import java.time.LocalDate
import java.time.LocalDateTime
import org.junit.Assert.assertEquals
import org.junit.Test

class AlarmEditorDefaultsTest {
    private val today = LocalDate.of(2026, 11, 8)
    private val evening = LocalDateTime.of(2026, 11, 8, 22, 0)

    @Test
    fun aNewAlarmIsASingleOccurrenceInTheNextHour() {
        val state = newAlarm(evening)
        assertEquals(RepeatKind.ONCE, state.repeat)
        assertEquals(today.atTime(23, 0), state.onceDate?.atTime(state.hour, state.minute))
    }

    @Test
    fun aNewAlarmOpenedBeforeMidnightStartsTomorrow() {
        val state = newAlarm(today.atTime(23, 30))
        assertEquals(today.plusDays(1).atTime(0, 0), state.onceDate?.atTime(state.hour, state.minute))
    }

    @Test
    fun aPickedTimeMovesTheDateUntilTheUserPicksOne() {
        val morning = newAlarm(evening).withTime(evening, hour = 7, minute = 0)
        assertEquals(today.plusDays(1), morning.onceDate)
        assertEquals(today, morning.withTime(evening, hour = 22, minute = 30).onceDate)
        val picked = morning.copy(onceDate = today.plusDays(5), datePicked = true)
        assertEquals(today.plusDays(5), picked.withTime(evening, hour = 22, minute = 30).onceDate)
    }

    @Test
    fun aRepeatingAlarmMadeSingleGetsTheNextFreeDate() {
        val repeating = newAlarm(evening).withTime(evening, 7, 0).withRepeat(evening, RepeatKind.DAILY, emptySet())
        assertEquals(null, repeating.onceDate)
        assertEquals(today.plusDays(1), repeating.withRepeat(evening, RepeatKind.ONCE, emptySet()).onceDate)
    }

    @Test
    fun editedAlarmKeepsItsRepeatKind() {
        val existing = AlarmEditorDraft(
            existingId = "s1",
            hour = 7,
            minute = 0,
            repeat = RepeatKind.WEEKDAYS,
            weekdays = listOf(1, 2, 3, 4, 5),
        )
        val restored = AlarmEditorDraftCodec.fromMap(AlarmEditorDraftCodec.toMap(existing))!!
        assertEquals(RepeatKind.WEEKDAYS, restored.repeat)
        assertEquals(listOf(1, 2, 3, 4, 5), restored.weekdays)
    }
}
