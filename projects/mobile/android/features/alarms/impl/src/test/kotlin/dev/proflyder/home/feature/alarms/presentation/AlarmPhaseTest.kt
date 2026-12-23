package dev.proflyder.home.feature.alarms.presentation

import dev.proflyder.home.core.model.RepeatKind
import dev.proflyder.home.core.model.Schedule
import dev.proflyder.home.core.model.ScheduleKind
import dev.proflyder.home.core.model.WallTime
import org.junit.Assert.assertEquals
import org.junit.Test

class AlarmPhaseTest {
    private val now = 1_800_000_000L

    @Test
    fun idleAlarmHasNoActions() {
        assertEquals(AlarmPhase.IDLE, alarmPhase(alarm(), now))
    }

    @Test
    fun liveOccurrenceHasActions() {
        assertEquals(
            AlarmPhase.RINGING,
            alarmPhase(
                alarm(activeOccurrence = now, activeUntil = now + 60),
                now,
            ),
        )
    }

    @Test
    fun expiredOccurrenceReturnsToIdle() {
        assertEquals(
            AlarmPhase.IDLE,
            alarmPhase(
                alarm(activeOccurrence = now, activeUntil = now - 1),
                now,
            ),
        )
    }

    @Test
    fun aSnoozeWinsOverTheRingWindowTheServerMovesPastIt() {
        val snoozed = alarm(activeOccurrence = now - 60, activeUntil = now + 900, snoozeUntil = now + 300)
        assertEquals(AlarmPhase.SNOOZED, alarmPhase(snoozed, now))
        assertEquals(AlarmPhase.RINGING, alarmPhase(snoozed, now + 300))
        assertEquals(AlarmPhase.IDLE, alarmPhase(snoozed, now + 900))
    }

    @Test
    fun openEndedOccurrenceHasActions() {
        assertEquals(
            AlarmPhase.RINGING,
            alarmPhase(alarm(activeOccurrence = now, activeUntil = 0), now),
        )
    }

    private fun alarm(
        activeOccurrence: Long = 0,
        activeUntil: Long = 0,
        snoozeUntil: Long = 0,
    ): Schedule = Schedule(
        id = "alarm-1",
        label = "Work",
        kind = ScheduleKind.ALARM,
        at = WallTime(10, 0),
        onceDate = "",
        repeat = RepeatKind.WEEKDAYS,
        weekdays = listOf(1, 2, 3, 4, 5),
        nextDueUnix = now + 3600,
        enabled = true,
        snoozeUntilUnix = snoozeUntil,
        lastFiredUnix = 0,
        snoozeCount = 0,
        revision = 1,
        createdUnix = 0,
        updatedUnix = 0,
        activeOccurrenceUnix = activeOccurrence,
        activeUntilUnix = activeUntil,
    )
}
