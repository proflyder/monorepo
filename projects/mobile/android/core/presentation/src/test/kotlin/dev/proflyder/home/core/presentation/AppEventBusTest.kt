package dev.proflyder.home.core.presentation

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class AppEventBusTest {
    private data class ScheduleChanged(val id: String) : AppEvent

    private data object ThemeChanged : AppEvent

    @Test
    fun subscribersReceiveEventsInOrder() = runTest(UnconfinedTestDispatcher()) {
        val bus: AppEventBus = SharedFlowAppEventBus()
        val received = mutableListOf<AppEvent>()
        backgroundScope.launch { bus.events.collect { received += it } }
        bus.publish(ScheduleChanged("alarm-1"))
        bus.publish(ThemeChanged)
        bus.publish(ScheduleChanged("timer-2"))
        assertEquals(listOf(ScheduleChanged("alarm-1"), ThemeChanged, ScheduleChanged("timer-2")), received)
    }
}
