package dev.proflyder.home.feature.alarms.presentation

import dev.proflyder.home.core.testing.ScheduleFixtures.schedule
import org.junit.Assert.assertEquals
import org.junit.Test

class UpcomingAlarmRulesTest {
    private val now = 1_000L

    @Test
    fun aRingingAlarmLeadsAndDisabledOrUnscheduledAlarmsAreHidden() {
        val alarms = listOf(
            schedule("next").copy(nextDueUnix = now + 60),
            schedule("later").copy(nextDueUnix = now + 600),
            schedule("ringing").copy(nextDueUnix = now + 86_400, activeOccurrenceUnix = now - 10, activeUntilUnix = now + 60),
            schedule("off", enabled = false).copy(nextDueUnix = now + 30),
            schedule("unscheduled"),
        )
        val upcoming = UpcomingAlarmRules.upcoming(alarms, now)
        assertEquals(listOf("ringing", "next", "later"), upcoming.map { it.alarm.id })
        assertEquals(listOf(AlarmPhase.RINGING, AlarmPhase.IDLE, AlarmPhase.IDLE), upcoming.map { it.phase })
    }

    @Test
    fun aSnoozedOneShotAlarmStaysListedAtItsSnoozeTime() {
        val snoozed = schedule("snoozed", enabled = false)
            .copy(activeOccurrenceUnix = now - 60, activeUntilUnix = now + 900, snoozeUntilUnix = now + 300)
        val upcoming = UpcomingAlarmRules.upcoming(listOf(schedule("next").copy(nextDueUnix = now + 600), snoozed), now)
        assertEquals(listOf("snoozed", "next"), upcoming.map { it.alarm.id })
        assertEquals(AlarmPhase.SNOOZED, upcoming.first().phase)
        assertEquals(now + 300, upcoming.first().dueUnix)
    }

    @Test
    fun atMostThreeAlarmsAreShown() {
        val alarms = (1..5).map { schedule("a$it").copy(nextDueUnix = now + it) }
        assertEquals(UpcomingAlarmRules.MAX_ROWS, UpcomingAlarmRules.upcoming(alarms, now).size)
    }
}
