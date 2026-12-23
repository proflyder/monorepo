package dev.proflyder.home.feature.control.presentation

import dev.proflyder.home.core.model.ScheduleKind
import dev.proflyder.home.core.model.ServerClock
import dev.proflyder.home.core.testing.FakeClock
import dev.proflyder.home.core.testing.ScheduleFixtures.schedule
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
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
            HubViews(ServerClock(clock)).of(MutableStateFlow(emptyList()), MutableStateFlow(listOf(reminder))).collect(views::add)
        }
        runCurrent()
        assertEquals(0, views.last().cards.size)
        clock.advanceMillis(MINUTE_MILLIS)
        advanceTimeBy(MINUTE_MILLIS + 1)
        assertEquals(1, views.last().cards.size)
    }

    private companion object {
        const val DAY_SECONDS = 86_400L
        const val MINUTE_MILLIS = 60_000L
    }
}
