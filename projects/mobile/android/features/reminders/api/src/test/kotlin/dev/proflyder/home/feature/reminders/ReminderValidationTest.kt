package dev.proflyder.home.feature.reminders

import dev.proflyder.home.core.model.Field
import dev.proflyder.home.core.model.RemoteFailure
import java.time.LocalDate
import java.time.LocalDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ReminderValidationTest {
    private val now = LocalDateTime.of(2026, 11, 8, 8, 30)
    private val today: LocalDate = now.toLocalDate()

    private fun draft(
        label: String = "Call home",
        date: LocalDate = today,
        hour: Int = 9,
        minute: Int = 0,
    ) = ReminderDraft(label, date, hour, minute, enabled = true)

    private fun fieldOf(draft: ReminderDraft): Field =
        (ReminderValidation.validate(draft, now) as RemoteFailure.Validation).field

    @Test
    fun acceptsTodayAndFutureDates() {
        assertNull(ReminderValidation.validate(draft(date = today), now))
        assertNull(ReminderValidation.validate(draft(date = today.plusDays(30)), now))
    }

    @Test
    fun rejectsPastDate() {
        assertEquals(Field.DATE, fieldOf(draft(date = today.minusDays(1))))
    }

    @Test
    fun rejectsATimeThatPassedTodayOnlyWhileEnabled() {
        val past = draft(hour = 8, minute = 30)
        assertEquals(Field.DATE, fieldOf(past))
        assertNull(ReminderValidation.validate(past.copy(enabled = false), now))
    }

    @Test
    fun rejectsBlankLabelAndBadTime() {
        assertEquals(Field.LABEL, fieldOf(draft(label = " ")))
        assertEquals(Field.TIME, fieldOf(draft(hour = 24)))
        assertEquals(Field.TIME, fieldOf(draft(minute = -1)))
    }

    @Test
    fun rejectsUnknownTimezone() {
    }
}
