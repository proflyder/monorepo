package dev.proflyder.home.feature.control.presentation

import dev.proflyder.home.core.model.ScheduleKind
import dev.proflyder.home.core.model.ServerClock
import dev.proflyder.home.core.model.Timer
import dev.proflyder.home.core.model.TimerState
import dev.proflyder.home.core.testing.FakeClock
import dev.proflyder.home.core.testing.ScheduleFixtures.schedule
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class HubViewsTest {
    @Test
    fun aReminderAppearsWhenItEntersTheWindowWithoutANewList() = runTest {
        val clock = FakeClock()
        val reminder = schedule("call", kind = ScheduleKind.REMINDER).copy(nextDueUnix = DAY_SECONDS + 30)
        val views = mutableListOf<HubView>()
        backgroundScope.launch {
            HubViews(ServerClock(clock)).of(MutableStateFlow(emptyList()), MutableStateFlow(listOf(reminder)), flowOf(true)).collect(views::add)
        }
        runCurrent()
        assertEquals(0, views.last().cards.size)
        clock.advanceMillis(MINUTE_MILLIS)
        advanceTimeBy(MINUTE_MILLIS + 1)
        assertEquals(1, views.last().cards.size)
    }

    @Test
    fun theCountdownStopsWhileTheScreenIsHidden() = runTest {
        val visible = MutableStateFlow(true)
        var updates = 0
        val timer = Timer("t", "Tea", 60, 60, 60, TimerState.RUNNING, 1, 0, 0)
        backgroundScope.launch {
            HubViews(ServerClock(FakeClock())).of(flowOf(listOf(timer)), flowOf(emptyList()), visible).collect { updates++ }
        }
        advanceTimeBy(3_001)
        visible.value = false
        runCurrent()
        val whenHidden = updates
        advanceTimeBy(MINUTE_MILLIS)
        assertEquals(whenHidden, updates)
    }

    private companion object {
        const val DAY_SECONDS = 86_400L
        const val MINUTE_MILLIS = 60_000L
    }
}
