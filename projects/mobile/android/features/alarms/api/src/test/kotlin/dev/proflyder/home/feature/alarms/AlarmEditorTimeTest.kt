package dev.proflyder.home.feature.alarms

import java.time.LocalDateTime
import java.time.LocalTime
import org.junit.Assert.assertEquals
import org.junit.Test

class AlarmEditorTimeTest {
    private fun at(hour: Int, minute: Int): LocalDateTime = LocalDateTime.of(2026, 11, 8, hour, minute)

    private fun nextDay(hour: Int, minute: Int): LocalDateTime = at(hour, minute).plusDays(1)

    @Test
    fun defaultTimeRoundsUpToTheNextFullHour() {
        assertEquals(at(15, 0), defaultAlarmTime(at(14, 20)))
        assertEquals(at(15, 0), defaultAlarmTime(at(14, 59)))
    }

    @Test
    fun defaultTimeExactlyOnTheHourStaysInTheFuture() {
        assertEquals(at(15, 0), defaultAlarmTime(at(14, 0)))
    }

    @Test
    fun defaultTimeWrapsPastMidnight() {
        assertEquals(nextDay(0, 0), defaultAlarmTime(at(23, 30)))
        assertEquals(nextDay(0, 0), defaultAlarmTime(at(23, 0)))
        assertEquals(at(1, 0), defaultAlarmTime(at(0, 0)))
    }

    @Test
    fun quickOffsetsAreTheSingleDeclaredList() {
        assertEquals(listOf(15, 30, 60, 90, 120), ALARM_QUICK_OFFSETS_MINUTES)
    }

    @Test
    fun quickOffsetAddsUnroundedMinutesToNow() {
        val now = at(14, 20)
        assertEquals(at(14, 35), quickOffsetTime(now, 15))
        assertEquals(at(14, 50), quickOffsetTime(now, 30))
        assertEquals(at(15, 20), quickOffsetTime(now, 60))
        assertEquals(at(15, 50), quickOffsetTime(now, 90))
        assertEquals(at(16, 20), quickOffsetTime(now, 120))
    }

    @Test
    fun quickOffsetCrossesMidnight() {
        assertEquals(nextDay(0, 20), quickOffsetTime(at(23, 50), 30))
        assertEquals(nextDay(0, 10), quickOffsetTime(at(23, 40), 30))
    }

    @Test
    fun repeatedQuickOffsetDoesNotAccumulate() {
        val now = at(14, 20)
        val first = quickOffsetTime(now, 15)
        val second = quickOffsetTime(now, 15)
        assertEquals(first, second)
        assertEquals(at(14, 35), second)
    }

    @Test
    fun aTimeThatPassedTodayFallsOnTheNextDay() {
        val now = at(22, 0)
        assertEquals(now.toLocalDate(), nextAlarmDate(now, LocalTime.of(22, 1)))
        assertEquals(now.toLocalDate().plusDays(1), nextAlarmDate(now, LocalTime.of(22, 0)))
        assertEquals(now.toLocalDate().plusDays(1), nextAlarmDate(now, LocalTime.of(7, 0)))
    }
}
