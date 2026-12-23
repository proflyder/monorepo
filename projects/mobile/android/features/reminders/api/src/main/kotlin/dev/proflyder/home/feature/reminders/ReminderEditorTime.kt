package dev.proflyder.home.feature.reminders

import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime

val DEFAULT_REMINDER_TIME: LocalTime = LocalTime.of(9, 0)

fun nextReminderDate(now: LocalDateTime, time: LocalTime): LocalDate {
    val today = now.toLocalDate()
    return if (time.isAfter(now.toLocalTime())) today else today.plusDays(1)
}
