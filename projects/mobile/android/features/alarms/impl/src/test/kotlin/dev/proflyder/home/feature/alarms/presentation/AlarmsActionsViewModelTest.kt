package dev.proflyder.home.feature.alarms.presentation

import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.RepeatKind
import dev.proflyder.home.core.model.ServerClock
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.testing.FakeClock
import dev.proflyder.home.core.testing.ScheduleFixtures.schedule
import dev.proflyder.home.feature.alarms.AlarmEditorDestination
import dev.proflyder.home.feature.alarms.domain.RestoreAlarm
import dev.proflyder.home.feature.alarms.domain.SnoozeAlarm
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class AlarmsActionsViewModelTest {
    private val remote = FakeAlarmRemote(
        listOf(schedule("daily", hour = 9), schedule("once", hour = 8, repeat = RepeatKind.ONCE)),
    )

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    private val repository by lazy { remote.repository() }

    private fun actions() = AlarmsActionsViewModel(repository, SnoozeAlarm(repository), RestoreAlarm(repository))

    @Test
    fun disablingARepeatingAlarmAsksAndKeepsItEnabled() = runTest {
        val actions = actions()
        actions.dispatch(AlarmActionIntent.Toggle("daily", enabled = false))
        assertEquals(AlarmActionEvent.AskDisable("daily"), actions.events.first())
        assertTrue(checkNotNull(repository["daily"]).enabled)
        actions.dispatch(AlarmActionIntent.Toggle("once", enabled = false))
        assertFalse(checkNotNull(repository["once"]).enabled)
    }

    @Test
    fun enablingAPastAlarmOpensTheEditorInsteadOfAskingTheServer() = runTest {
        remote.alarms = listOf(schedule("old", repeat = RepeatKind.ONCE, onceDate = "2020-01-01").copy(enabled = false))
        remote.failure = null
        val actions = actions()
        actions.dispatch(AlarmActionIntent.Toggle("old", enabled = true))
        assertEquals(AlarmActionEvent.Rearm("old"), actions.events.first())
        assertFalse(checkNotNull(repository["old"]).enabled)
    }

    @Test
    fun refreshingTheHostReloadsTheHomeSection() {
        val section = UpcomingAlarmsViewModel(repository, SnoozeAlarm(repository), RestoreAlarm(repository), ServerClock(FakeClock()))
        val calls = remote.listCalls
        section.dispatch(UpcomingAlarmsIntent.Refresh)
        assertEquals(calls + 1, remote.listCalls)
    }

    @Test
    fun aFailedToggleRollsTheStoreBack() = runTest {
        val actions = actions()
        remote.failure = RemoteFailure.Timeout
        actions.dispatch(AlarmActionIntent.Toggle("once", enabled = false))
        assertTrue(checkNotNull(repository["once"]).enabled)
        assertEquals(AlarmActionEvent.Failure(RemoteFailure.Timeout), actions.events.first())
    }

    @Test
    fun deletionAsksFirstThenOffersUndoThatRestoresTheAlarm() = runTest {
        val actions = actions()
        actions.dispatch(AlarmActionIntent.RequestDelete("daily"))
        assertEquals(AlarmActionEvent.ConfirmDelete("daily"), actions.events.first())
        actions.dispatch(AlarmActionIntent.Delete("daily"))
        assertNull(repository["daily"])
        assertEquals("daily", actions.state.value.undo?.alarm?.id)
        actions.dispatch(AlarmActionIntent.Undo)
        assertNull(actions.state.value.undo)
        assertEquals(listOf("once", "daily"), repository.items.value.map { it.label })
    }

    @Test
    fun theListAndTheHomeSectionShareOneStore() {
        val list = AlarmsViewModel(repository)
        val section = UpcomingAlarmsViewModel(repository, SnoozeAlarm(repository), RestoreAlarm(repository), ServerClock(FakeClock()))
        val actions = actions()
        remote.alarms = remote.alarms.map { it.copy(nextDueUnix = 100) }
        repository.refresh(dev.proflyder.home.core.data.RefreshMode.SOFT)
        assertEquals(2, section.state.value.alarms.size)
        actions.dispatch(AlarmActionIntent.Toggle("once", enabled = false))
        assertFalse(list.state.value.alarms.first { it.id == "once" }.enabled)
        assertEquals(listOf("daily"), section.state.value.alarms.map { it.alarm.id })
    }

    @Test
    fun aTapOnASnoozedAlarmOpensItAndATapOnARingingOneStopsIt() = runTest {
        val now = 1_000L
        val ringing = schedule("a").copy(activeOccurrenceUnix = now - 60, activeUntilUnix = now + 900)
        remote.alarms = listOf(ringing.copy(snoozeUntilUnix = now + 300))
        val clock = ServerClock(FakeClock()).apply { sync(now) }
        val section = UpcomingAlarmsViewModel(repository, SnoozeAlarm(repository), RestoreAlarm(repository), clock)
        repository.refresh(dev.proflyder.home.core.data.RefreshMode.SOFT)
        section.dispatch(UpcomingAlarmsIntent.Open("a"))
        assertEquals(UpcomingAlarmsEvent.OpenRoute(Route.Screen(AlarmEditorDestination("a"))), section.events.first())
        assertEquals(emptyList<String>(), remote.stops)
        remote.alarms = listOf(ringing)
        repository.refresh(dev.proflyder.home.core.data.RefreshMode.SOFT)
        section.dispatch(UpcomingAlarmsIntent.Open("a"))
        assertEquals(listOf("a"), remote.stops)
    }

    @Test
    fun aFailedUndoKeepsTheAlarmAndRetriesWithTheSameKey() = runTest {
        val actions = actions()
        actions.dispatch(AlarmActionIntent.Delete("daily"))
        remote.failure = RemoteFailure.Timeout
        actions.dispatch(AlarmActionIntent.Undo)
        assertEquals("daily", actions.state.value.undo?.alarm?.id)
        assertEquals(RemoteFailure.Timeout, actions.state.value.undo?.failure)
        remote.failure = null
        actions.dispatch(AlarmActionIntent.Undo)
        assertNull(actions.state.value.undo)
        assertEquals(listOf("once", "daily"), repository.items.value.map { it.label })
        assertEquals(1, remote.createKeys.toSet().size)
    }

    @Test
    fun aRestoredAlarmKeepsItsSkippedOccurrence() = runTest {
        remote.alarms = listOf(schedule("daily").copy(nextDueUnix = 3 * DAY), schedule("other"))
        remote.createdDueUnix = DAY
        val actions = actions()
        actions.dispatch(AlarmActionIntent.Delete("daily"))
        actions.dispatch(AlarmActionIntent.Undo)
        assertEquals(3 * DAY, repository.items.value.first { it.label == "daily" }.nextDueUnix)
    }

    @Test
    fun aSlowRequestBlocksNeitherAnotherAlarmNorStop() = runTest {
        val actions = actions()
        val gate = CompletableDeferred<Unit>()
        remote.toggleGate = gate
        actions.dispatch(AlarmActionIntent.TurnOff("daily"))
        actions.dispatch(AlarmActionIntent.Stop("daily"))
        actions.dispatch(AlarmActionIntent.Stop("once"))
        assertEquals(listOf("daily", "once"), remote.stops)
        gate.complete(Unit)
    }

    @Test
    fun theHomeSectionFollowsTheClockWhileItIsVisible() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        runTest(dispatcher) {
            val clock = FakeClock()
            remote.alarms = listOf(schedule("a").copy(activeOccurrenceUnix = 1, activeUntilUnix = 90, nextDueUnix = DAY))
            val section = UpcomingAlarmsViewModel(
                repository, SnoozeAlarm(repository), RestoreAlarm(repository), ServerClock(clock), { clock.wallMillis },
            )
            section.visibility.started()
            runCurrent()
            assertEquals(AlarmPhase.RINGING, section.state.value.alarms.single().phase)
            clock.advanceMillis(120_000)
            advanceTimeBy(60_001)
            assertEquals(AlarmPhase.IDLE, section.state.value.alarms.single().phase)
            assertEquals(120L, section.state.value.nowUnix)
            section.visibility.stopped()
            runCurrent()
        }
    }

    private companion object {
        const val DAY = 86_400L
    }
}
