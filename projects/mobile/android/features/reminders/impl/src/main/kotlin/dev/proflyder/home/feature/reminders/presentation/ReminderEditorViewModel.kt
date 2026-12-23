package dev.proflyder.home.feature.reminders.presentation

import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.navigation.destination
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.RepeatKind
import dev.proflyder.home.core.model.Schedule
import dev.proflyder.home.core.model.ScheduleKind
import dev.proflyder.home.core.model.WallTime
import dev.proflyder.home.core.model.isNotFound
import dev.proflyder.home.core.model.isRevisionConflict
import dev.proflyder.home.core.presentation.viewModel
import dev.proflyder.home.feature.reminders.di.RemindersFeatureScope
import dev.proflyder.home.feature.reminders.di.RemindersGraph
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.dropWhile
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.take
import dev.proflyder.home.core.presentation.EditorDraftCodec
import dev.proflyder.home.core.presentation.EditorDraftSession
import dev.proflyder.home.core.presentation.EditorStatus
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.ui.SavedStateViewModelFactory
import dev.proflyder.home.feature.reminders.DEFAULT_REMINDER_TIME
import dev.proflyder.home.feature.reminders.ReminderDraft
import dev.proflyder.home.feature.reminders.ReminderEditorCompletion
import dev.proflyder.home.feature.reminders.ReminderEditorDestination
import dev.proflyder.home.feature.reminders.ReminderEditorDraft
import dev.proflyder.home.feature.reminders.ReminderEditorDraftCodec
import dev.proflyder.home.feature.reminders.ReminderRepository
import dev.proflyder.home.feature.reminders.domain.SaveReminder
import dev.proflyder.home.feature.reminders.nextReminderDate
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime

internal data class ReminderEditorUiState(
    val existing: Schedule? = null,
    val label: String = "",
    val date: LocalDate,
    val datePicked: Boolean = false,
    val hour: Int,
    val minute: Int,
    val enabled: Boolean = true,
    val status: EditorStatus = EditorStatus(),
    val conflict: Boolean = false,
    val editing: Boolean = false,
)

internal sealed interface ReminderEditorIntent {
    data class SetLabel(val value: String) : ReminderEditorIntent
    data class SetDate(val value: LocalDate) : ReminderEditorIntent
    data class SetTime(val hour: Int, val minute: Int) : ReminderEditorIntent
    data class SetEnabled(val value: Boolean) : ReminderEditorIntent
    data object PickDate : ReminderEditorIntent
    data object PickTime : ReminderEditorIntent
    data object Save : ReminderEditorIntent
    data object RequestDelete : ReminderEditorIntent
    data object Delete : ReminderEditorIntent
    data object CompletionShown : ReminderEditorIntent
}

internal sealed interface ReminderEditorEvent {
    data class PickDate(val selected: LocalDate) : ReminderEditorEvent
    data class PickTime(val hour: Int, val minute: Int) : ReminderEditorEvent
    data object ConfirmDelete : ReminderEditorEvent
    data class Completed(val completion: ReminderEditorCompletion) : ReminderEditorEvent
    data class OpenRoute(val route: Route) : ReminderEditorEvent
}

internal object ReminderDraftCodec : EditorDraftCodec<ReminderEditorDraft> {
    override fun encode(draft: ReminderEditorDraft): Map<String, Any?> = ReminderEditorDraftCodec.toMap(draft)

    override fun decode(values: Map<String, Any?>): ReminderEditorDraft? = ReminderEditorDraftCodec.fromMap(values)
}

internal typealias ReminderDraftSession = EditorDraftSession<ReminderEditorDraft, ReminderDraft, ReminderEditorCompletion>

internal class ReminderEditorViewModel(
    private val repository: ReminderRepository,
    private val saveReminder: SaveReminder,
    private val session: ReminderDraftSession,
    private val reminderId: String?,
    private val rearm: Boolean = false,
    private val now: () -> LocalDateTime = LocalDateTime::now,
) : StateViewModel<ReminderEditorUiState, ReminderEditorIntent, ReminderEditorEvent>(
    session.restored?.toUiState() ?: newReminder(now()).copy(editing = reminderId != null),
) {
    init {
        session.restored?.takeIf { it.existingId == null }?.let { session.adoptRestoredCreate(it.toUiState().toDraft()) }
        session.pendingCompletion?.let { emit(ReminderEditorEvent.Completed(it)) }
        start()
    }

    override fun handle(intent: ReminderEditorIntent) {
        when (intent) {
            is ReminderEditorIntent.SetLabel -> edit { copy(label = intent.value) }
            is ReminderEditorIntent.SetDate -> edit { copy(date = intent.value, datePicked = true) }
            is ReminderEditorIntent.SetTime -> edit { withTime(now(), intent.hour, intent.minute) }
            is ReminderEditorIntent.SetEnabled -> edit { copy(enabled = intent.value) }
            ReminderEditorIntent.PickDate -> emit(ReminderEditorEvent.PickDate(currentState.date))
            ReminderEditorIntent.PickTime -> emit(ReminderEditorEvent.PickTime(currentState.hour, currentState.minute))
            ReminderEditorIntent.Save -> save()
            ReminderEditorIntent.RequestDelete -> emit(ReminderEditorEvent.ConfirmDelete)
            ReminderEditorIntent.Delete -> delete()
            ReminderEditorIntent.CompletionShown -> {
                session.consumeCompletion()
                emit(ReminderEditorEvent.OpenRoute(Route.Back))
            }
        }
    }

    private fun start() {
        val restored = session.restored
        val id = reminderId ?: restored?.existingId
        when {
            id == null -> session.persist(currentState.toEditorDraft())
            session.pendingCompletion == null -> follow(id, restored != null)
        }
    }

    private fun follow(id: String, restored: Boolean) {
        closeWhenRemoved(id)
        val known = repository[id]
        when {
            restored && known == null -> confirmExists(id)
            restored -> Unit
            known != null -> loaded(known)
            else -> fetch(id)
        }
    }

    private fun confirmExists(id: String) {
        launch {
            if (repository.load(id).failureOrNull()?.isNotFound() == true) emit(ReminderEditorEvent.OpenRoute(Route.Back))
        }
    }

    private fun closeWhenRemoved(reminderId: String) {
        repository.observe(reminderId)
            .dropWhile { it == null }
            .filter { it == null && !currentState.status.saving }
            .take(1)
            .onEach { emit(ReminderEditorEvent.OpenRoute(Route.Back)) }
            .launchIn(viewModelScope)
    }

    private fun fetch(reminderId: String) {
        updateState { copy(status = status.loadingStarted()) }
        launch {
            when (val result = repository.load(reminderId)) {
                is Outcome.Success -> loaded(result.value)
                is Outcome.Failure -> updateState { copy(status = status.loadFailed(result.failure)) }
            }
        }
    }

    private fun loaded(reminder: Schedule) {
        updateState { reminder.toUiState().let { if (rearm) it.rearmed(now()) else it } }
        session.persist(currentState.toEditorDraft())
    }

    private fun edit(transform: ReminderEditorUiState.() -> ReminderEditorUiState) {
        updateState(transform)
        session.edited(currentState.toEditorDraft())
    }

    private fun save() {
        val current = currentState
        if (current.status.saving) return
        val draft = current.toDraft()
        updateState { copy(status = status.savingStarted(), conflict = false) }
        launch {
            val result = session.submit(draft.takeIf { current.existing == null }) { key ->
                saveReminder(current.existing, draft, key, now())
            }
            onSaved(current.existing, result)
        }
    }

    private suspend fun onSaved(existing: Schedule?, result: Outcome<Schedule>) {
        val conflict = result.failureOrNull()?.takeIf { it.isRevisionConflict() }
        if (conflict != null && existing != null) return adoptLatest(existing.id, conflict)
        if (result is Outcome.Success) updateState { copy(existing = result.value) }
        finish(result, ReminderEditorCompletion.SAVED)
    }

    private fun delete() {
        val existing = currentState.existing ?: return
        if (currentState.status.saving) return
        updateState { copy(status = status.savingStarted()) }
        launch { finish(repository.delete(existing.id), ReminderEditorCompletion.DELETED) }
    }

    private suspend fun adoptLatest(id: String, conflict: RemoteFailure) {
        val latest = repository.load(id)
        if (latest.failureOrNull()?.isNotFound() == true) emit(ReminderEditorEvent.OpenRoute(Route.Back))
        updateState {
            copy(existing = latest.getOrNull() ?: existing, status = status.settled(conflict), conflict = latest is Outcome.Success)
        }
        session.persist(currentState.toEditorDraft())
    }

    private fun finish(result: Outcome<*>, completion: ReminderEditorCompletion) {
        val failure = (result as? Outcome.Failure)?.failure
        updateState { copy(status = status.settled(failure)) }
        if (failure != null) return
        session.persist(currentState.toEditorDraft())
        session.complete(completion)
        emit(ReminderEditorEvent.Completed(completion))
    }
}

@ContributesIntoMap(AppScope::class, binding = binding<SavedStateViewModelFactory>())
@ClassKey(ReminderEditorViewModel::class)
@Inject
class ReminderEditorViewModelSource internal constructor(
    private val scope: RemindersFeatureScope,
    private val settings: ConnectionSettingsStore,
) : SavedStateViewModelFactory {
    override fun create(savedState: SavedStateHandle): ViewModel = scope.viewModel { graph ->
        build(graph, savedState, savedState.destination(ReminderEditorDestination))
    }

    private fun build(graph: RemindersGraph, savedState: SavedStateHandle, destination: ReminderEditorDestination?) = ReminderEditorViewModel(
        repository = graph.repository,
        saveReminder = graph.saveReminder,
        session = EditorDraftSession(savedState, KEY_PREFIX, ReminderDraftCodec, ReminderEditorCompletion.entries) {
            settings.config.value.endpoint?.baseUrl().orEmpty()
        },
        reminderId = destination?.reminderId,
        rearm = destination?.rearm == true,
    )

    private companion object {
        const val KEY_PREFIX = "reminder"
    }
}

internal fun newReminder(now: LocalDateTime): ReminderEditorUiState = ReminderEditorUiState(
    date = nextReminderDate(now, DEFAULT_REMINDER_TIME),
    hour = DEFAULT_REMINDER_TIME.hour,
    minute = DEFAULT_REMINDER_TIME.minute,
)

internal fun ReminderEditorUiState.withTime(now: LocalDateTime, hour: Int, minute: Int): ReminderEditorUiState {
    val next = nextReminderDate(now, LocalTime.of(hour, minute))
    return copy(hour = hour, minute = minute, date = if (datePicked) date else next)
}

internal fun ReminderEditorUiState.isPast(now: LocalDateTime): Boolean = !date.atTime(hour, minute).isAfter(now)

internal fun ReminderEditorUiState.rearmed(now: LocalDateTime): ReminderEditorUiState =
    copy(enabled = true, date = nextReminderDate(now, LocalTime.of(hour, minute)), datePicked = false)

internal fun ReminderEditorUiState.toDraft(): ReminderDraft =
    ReminderDraft(label = label, date = date, hour = hour, minute = minute, enabled = enabled)

internal fun ReminderEditorUiState.toEditorDraft(): ReminderEditorDraft = ReminderEditorDraft(
    existingId = existing?.id,
    existingRevision = existing?.revision,
    label = label,
    date = date,
    datePicked = datePicked,
    hour = hour,
    minute = minute,
    enabled = enabled,
)

internal fun Schedule.toUiState(): ReminderEditorUiState = ReminderEditorUiState(
    existing = this,
    label = label,
    date = runCatching { LocalDate.parse(onceDate) }.getOrDefault(LocalDate.now()),
    datePicked = true,
    hour = at.hour,
    minute = at.minute,
    enabled = enabled,
    editing = true,
)

internal fun ReminderEditorDraft.toUiState(): ReminderEditorUiState = ReminderEditorUiState(
    existing = restoredExisting(),
    label = label,
    date = date,
    datePicked = datePicked,
    hour = hour,
    minute = minute,
    enabled = enabled,
    editing = existingId != null,
)

internal fun ReminderEditorDraft.restoredExisting(): Schedule? {
    val id = existingId ?: return null
    return Schedule(
        id = id,
        label = label,
        kind = ScheduleKind.REMINDER,
        at = WallTime(hour, minute),
        onceDate = date.toString(),
        repeat = RepeatKind.ONCE,
        weekdays = emptyList(),
        nextDueUnix = 0,
        enabled = enabled,
        snoozeUntilUnix = 0,
        lastFiredUnix = 0,
        snoozeCount = 0,
        revision = existingRevision ?: 0,
        createdUnix = 0,
        updatedUnix = 0,
    )
}
