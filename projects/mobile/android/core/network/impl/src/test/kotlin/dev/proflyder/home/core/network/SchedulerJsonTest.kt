package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.RepeatKind
import dev.proflyder.home.core.model.ScheduleKind
import dev.proflyder.home.core.model.TimerState
import dev.proflyder.home.core.testing.TestFixtures
import kotlinx.serialization.KSerializer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SchedulerJsonTest {
    private fun <T> decode(type: KSerializer<T>, fixture: String): T = NetworkJson.decodeFromString(type, TestFixtures.read(fixture))

    @Test
    fun parsesInt64FromStringsAndNumbers() {
        val timer = decode(TimerDto.serializer(), "timer_paused.json").toDomain()
        assertEquals(3600L, timer.durationSeconds)
        assertEquals(12L, timer.remainingSeconds)
        assertEquals(99L, timer.dueUnix)
        assertEquals(7L, timer.revision)
        assertEquals(TimerState.PAUSED, timer.state)
    }

    @Test
    fun unknownEnumsFallBackToUnspecified() {
        val schedule = decode(ScheduleDto.serializer(), "schedule_future.json").toDomain()
        assertEquals(ScheduleKind.UNSPECIFIED, schedule.kind)
        assertEquals(RepeatKind.UNSPECIFIED, schedule.repeat)
    }

    @Test
    fun missingWallTimeParsesAsMidnightNotAsCrash() {
        val schedule = decode(ScheduleDto.serializer(), "schedule_minimal.json").toDomain()
        assertEquals(0, schedule.at.hour)
        assertEquals(0, schedule.at.minute)
        assertEquals("", schedule.label)
    }

    @Test
    fun parsesActiveOccurrenceFieldsFromAddendum() {
        val schedule = decode(ScheduleDto.serializer(), "schedule_active.json").toDomain()
        assertEquals(111L, schedule.activeOccurrenceUnix)
        assertEquals(222L, schedule.activeUntilUnix)
    }

    @Test
    fun statusParsesQueueAndConsumerFieldsTolerantly() {
        val status = decode(SchedulerStatusDto.serializer(), "status_dev.json").toDomain()
        assertEquals("dev", status.version)
        assertEquals(3, status.schemaVersion)
        assertEquals(1000L, status.nowUnix)
        assertTrue(status.consumers.isEmpty())
    }
}
