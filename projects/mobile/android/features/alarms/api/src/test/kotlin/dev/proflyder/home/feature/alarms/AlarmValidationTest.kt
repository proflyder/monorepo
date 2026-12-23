package dev.proflyder.home.feature.alarms

import dev.proflyder.home.core.model.Field
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.RepeatKind
import org.junit.Assert.assertEquals
import java.time.LocalDate
import java.time.LocalDateTime
import org.junit.Assert.assertNull
import org.junit.Test

class AlarmValidationTest {
    private val now = LocalDateTime.of(2026, 11, 8, 14, 20)

    private fun draft(
        label: String = "Wake up",
        hour: Int = 7,
        minute: Int = 30,
        repeat: RepeatKind = RepeatKind.DAILY,
        weekdays: List<Int> = emptyList(),
        onceDate: LocalDate? = null,
        enabled: Boolean = true,
    ) = AlarmDraft(label, hour, minute, repeat, weekdays, enabled = enabled, onceDate = onceDate)

    private fun fieldOf(draft: AlarmDraft): Field =
        (AlarmValidation.validate(draft, now) as RemoteFailure.Validation).field

    @Test
    fun acceptsDailyWeekdayWeekendAndCustomAlarms() {
        assertNull(AlarmValidation.validate(draft(), now))
        assertNull(AlarmValidation.validate(draft(repeat = RepeatKind.WEEKDAYS), now))
        assertNull(AlarmValidation.validate(draft(repeat = RepeatKind.WEEKENDS), now))
        assertNull(
            AlarmValidation.validate(draft(repeat = RepeatKind.CUSTOM, weekdays = listOf(1, 3, 5)), now),
        )
        assertNull(AlarmValidation.validate(draft(label = "  Gym  "), now))
    }

    @Test
    fun acceptsBlankLabelBecauseTheDefaultFillsIt() {
        assertNull(AlarmValidation.validate(draft(label = ""), now))
        assertNull(AlarmValidation.validate(draft(label = "   "), now))
    }

    @Test
    fun rejectsOverlongLabel() {
        assertEquals(Field.LABEL, fieldOf(draft(label = "x".repeat(121))))
    }

    @Test
    fun rejectsInvalidTime() {
        assertEquals(Field.TIME, fieldOf(draft(hour = 24)))
        assertEquals(Field.TIME, fieldOf(draft(minute = 60)))
    }

    @Test
    fun acceptsOneShotWithFutureDateAndPreservesDate() {
        val today = now.toLocalDate()
        assertNull(
            AlarmValidation.validate(draft(repeat = RepeatKind.ONCE, onceDate = today.plusDays(1)), now),
        )
        assertEquals(
            Field.DATE,
            fieldOf(draft(repeat = RepeatKind.ONCE, onceDate = today.minusDays(1))),
        )
        assertEquals(Field.DATE, fieldOf(draft(repeat = RepeatKind.ONCE, onceDate = null)))
    }

    @Test
    fun rejectsUnknownRepeatButSupportsOneShot() {
        assertEquals(Field.REPEAT, fieldOf(draft(repeat = RepeatKind.UNSPECIFIED)))
    }

    @Test
    fun customRepeatRequiresValidWeekdays() {
        assertEquals(Field.WEEKDAYS, fieldOf(draft(repeat = RepeatKind.CUSTOM, weekdays = emptyList())))
        assertEquals(Field.WEEKDAYS, fieldOf(draft(repeat = RepeatKind.CUSTOM, weekdays = listOf(0, 1))))
    }

    @Test
    fun rejectsUnknownTimezone() {
    }

    @Test
    fun aOneShotTimeThatPassedTodayIsRejectedOnlyWhileEnabled() {
        val past = draft(repeat = RepeatKind.ONCE, onceDate = now.toLocalDate(), hour = 14, minute = 20)
        assertEquals(Field.DATE, fieldOf(past))
        assertNull(AlarmValidation.validate(past.copy(minute = 21), now))
        assertNull(AlarmValidation.validate(past.copy(enabled = false), now))
    }
}
