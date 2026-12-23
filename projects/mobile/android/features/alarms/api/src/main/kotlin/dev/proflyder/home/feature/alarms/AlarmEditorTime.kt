package dev.proflyder.home.feature.alarms

import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.temporal.ChronoUnit

val ALARM_QUICK_OFFSETS_MINUTES: List<Int> = listOf(15, 30, 60, 90, 120)

fun defaultAlarmTime(now: LocalDateTime): LocalDateTime = now.truncatedTo(ChronoUnit.HOURS).plusHours(1)

fun quickOffsetTime(now: LocalDateTime, offsetMinutes: Int): LocalDateTime {
    require(offsetMinutes >= 0) { "quick offset must be non-negative" }
    return now.truncatedTo(ChronoUnit.MINUTES).plusMinutes(offsetMinutes.toLong())
}

fun nextAlarmDate(now: LocalDateTime, time: LocalTime): LocalDate {
    val today = now.toLocalDate()
    return if (time.isAfter(now.toLocalTime())) today else today.plusDays(1)
}
