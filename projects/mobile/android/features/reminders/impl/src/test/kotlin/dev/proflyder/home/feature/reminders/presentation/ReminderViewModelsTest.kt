package dev.proflyder.home.feature.reminders.presentation

import dev.proflyder.home.core.testing.FakeSyncSignals
import androidx.lifecycle.SavedStateHandle
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.Schedule
import dev.proflyder.home.core.model.ScheduleKind
import dev.proflyder.home.core.presentation.EditorDraftSession
import dev.proflyder.home.core.data.RefreshMode
import dev.proflyder.home.core.data.FeatureLifetime
import dev.proflyder.home.feature.reminders.data.ReminderRemote
import dev.proflyder.home.feature.reminders.data.StoreReminderRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import dev.proflyder.home.core.testing.ScheduleFixtures.schedule
import dev.proflyder.home.feature.reminders.ReminderDraft
import dev.proflyder.home.feature.reminders.ReminderEditorCompletion
import dev.proflyder.home.feature.reminders.ReminderEditorDestination
import dev.proflyder.home.feature.reminders.domain.SaveReminder
import dev.proflyder.home.core.model.ConnectCode
import dev.proflyder.home.core.navigation.Route
import java.time.LocalDate
import java.time.LocalDateTime
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ReminderViewModelsTest {
    private val remote = FakeReminderRemote(
        listOf(
            reminder("late", "2026-11-23", hour = 10),
            reminder("early", "2026-11-23", hour = 9),
            reminder("first", "2026-11-22", hour = 18),
        ),
    )
    private val repository by lazy {
        StoreReminderRepository(remote, FeatureLifetime(CoroutineScope(Dispatchers.Unconfined + SupervisorJob())), FakeSyncSignals())
    }

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun remindersAreOrderedByDateThenTimeFromTheStore() {
        val viewModel = RemindersViewModel(repository)
        assertEquals(listOf("first", "early", "late"), viewModel.state.value.reminders.map { it.id })
    }

    @Test
    fun aFailedToggleRollsBack() = runTest {
        val viewModel = RemindersViewModel(repository)
        viewModel.dispatch(RemindersIntent.Refresh(RefreshMode.HARD))
        remote.failure = RemoteFailure.Timeout
        viewModel.dispatch(RemindersIntent.Toggle("early", enabled = false))
        assertEquals(RemindersEvent.Failure(RemoteFailure.Timeout), viewModel.events.first())
        assertEquals(true, viewModel.state.value.reminders.first { it.id == "early" }.enabled)
    }

    @Test
    fun theEditorRestoresItsDraftAndCompletesAfterDelete() = runTest {
        val saved = SavedStateHandle()
        val first = editor(saved, "early")
        first.dispatch(ReminderEditorIntent.SetLabel("Call"))
        val restored = editor(SavedStateHandle(saved.keys().associateWith { saved.get<Any?>(it) }), "early")
        assertEquals("Call", restored.state.value.label)
        restored.dispatch(ReminderEditorIntent.Delete)
        assertEquals(ReminderEditorEvent.Completed(ReminderEditorCompletion.DELETED), restored.events.first())
        assertFalse(restored.state.value.status.busy)
        assertEquals(null, repository["early"])
    }

    @Test
    fun aNewReminderStartsAtTheNextNineOClockAndFollowsThePickedTime() {
        val viewModel = editor(SavedStateHandle(), null)
        assertEquals(LocalDate.of(2026, 11, 21), viewModel.state.value.date)
        viewModel.dispatch(ReminderEditorIntent.SetTime(hour = 23, minute = 0))
        assertEquals(LocalDate.of(2026, 11, 20), viewModel.state.value.date)
        viewModel.dispatch(ReminderEditorIntent.SetDate(LocalDate.of(2026, 11, 25)))
        viewModel.dispatch(ReminderEditorIntent.SetTime(hour = 7, minute = 0))
        assertEquals(LocalDate.of(2026, 11, 25), viewModel.state.value.date)
    }

    @Test
    fun aRestoredEditorClosesWhenItsReminderWasDeletedWhileTheProcessWasDead() = runTest {
        val saved = SavedStateHandle()
        editor(saved, "early").dispatch(ReminderEditorIntent.SetLabel("Call"))
        repository.delete("early")
        remote.failure = RemoteFailure.Server(httpStatus = 404, code = ConnectCode.NOT_FOUND, message = "")
        val restored = editor(SavedStateHandle(saved.keys().associateWith { saved.get<Any?>(it) }), "early")
        assertEquals(ReminderEditorEvent.OpenRoute(Route.Back), restored.events.first())
    }

    @Test
    fun aRevisionConflictKeepsTheEditsAndTheNextSaveSucceeds() = runTest {
        val viewModel = editor(SavedStateHandle(), "early")
        viewModel.dispatch(ReminderEditorIntent.SetLabel("Call"))
        remote.reminders = remote.reminders.map { it.copy(label = "Elsewhere", revision = it.revision + 1) }
        viewModel.dispatch(ReminderEditorIntent.Save)
        assertTrue(viewModel.state.value.conflict)
        assertEquals("Call", viewModel.state.value.label)
        viewModel.dispatch(ReminderEditorIntent.Save)
        assertEquals(ReminderEditorEvent.Completed(ReminderEditorCompletion.SAVED), viewModel.events.first())
    }

    @Test
    fun enablingAPastReminderOpensTheEditorWithTheNextDate() = runTest {
        remote.reminders = listOf(reminder("old", "2026-11-01", hour = 9).copy(enabled = false))
        val list = RemindersViewModel(repository) { NOW }
        list.dispatch(RemindersIntent.Toggle("old", enabled = true))
        val route = Route.Screen(ReminderEditorDestination("old", rearm = true))
        assertEquals(RemindersEvent.OpenRoute(route), list.events.first())
        val state = editor(SavedStateHandle(), "old", rearm = true).state.value
        assertEquals(LocalDate.of(2026, 11, 21), state.date)
        assertTrue(state.enabled)
    }

    private fun editor(state: SavedStateHandle, id: String?, rearm: Boolean = false) = ReminderEditorViewModel(
        repository = repository,
        saveReminder = SaveReminder(repository),
        session = EditorDraftSession(state, "reminder", ReminderDraftCodec, ReminderEditorCompletion.entries) { "https://home" },
        reminderId = id,
        rearm = rearm,
        now = { NOW },
    )

    private fun reminder(id: String, date: String, hour: Int) =
        schedule(id, hour = hour, kind = ScheduleKind.REMINDER, onceDate = date)
}

private val NOW: LocalDateTime = LocalDateTime.of(2026, 11, 20, 22, 0)

internal class FakeReminderRemote(var reminders: List<Schedule>) : ReminderRemote {
    var failure: RemoteFailure? = null

    override suspend fun list(): Outcome<List<Schedule>> = answer(reminders)

    override suspend fun get(id: String): Outcome<Schedule> = answer(reminders.first { it.id == id })

    override suspend fun create(draft: ReminderDraft, idempotencyKey: String): Outcome<Schedule> = answer(reminders.first())

    override suspend fun update(existing: Schedule, draft: ReminderDraft): Outcome<Schedule> {
        val conflict = existing.revision != reminders.first { it.id == existing.id }.revision
        if (conflict) return Outcome.Failure(RemoteFailure.Server(409, ConnectCode.ABORTED, ""))
        return answer(existing.copy(label = draft.label))
    }

    override suspend fun setEnabled(id: String, enabled: Boolean): Outcome<Schedule> =
        answer(reminders.first { it.id == id }.copy(enabled = enabled))

    override suspend fun delete(id: String): Outcome<Boolean> = answer(true)

    private fun <T> answer(value: T): Outcome<T> = failure?.let { Outcome.Failure(it) } ?: Outcome.Success(value)
}
