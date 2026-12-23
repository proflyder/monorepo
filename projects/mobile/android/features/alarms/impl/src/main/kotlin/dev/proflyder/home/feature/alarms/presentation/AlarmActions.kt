package dev.proflyder.home.feature.alarms.presentation

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import dev.proflyder.home.core.designsystem.R as DesignR
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.Schedule
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.navigation.open
import dev.proflyder.home.core.navigation.requireNavigator
import dev.proflyder.home.core.presentation.DeliveredWhenStarted
import dev.proflyder.home.core.presentation.ExclusiveActions
import dev.proflyder.home.core.presentation.FlowKey
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.presentation.UndoWindow
import dev.proflyder.home.core.presentation.viewModel
import dev.proflyder.home.core.ui.BaseFragment
import dev.proflyder.home.core.ui.ViewModelSource
import dev.proflyder.home.feature.alarms.AlarmDisableChoice
import dev.proflyder.home.feature.alarms.AlarmEditorDestination
import dev.proflyder.home.feature.alarms.AlarmRepository
import dev.proflyder.home.feature.alarms.alarmDisableChoice
import dev.proflyder.home.feature.alarms.di.AlarmsFeatureScope
import dev.proflyder.home.feature.alarms.domain.RestoreAlarm
import dev.proflyder.home.feature.alarms.domain.SnoozeAlarm
import dev.proflyder.home.feature.alarms.impl.R
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import dev.proflyder.home.core.ui.Notices
import dev.proflyder.home.feature.alarms.isPastOneShot
import dev.proflyder.home.feature.alarms.nextTrigger
import java.time.Instant
import java.time.ZoneId
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.launch

internal object AlarmsFlow : FlowKey("alarms")

internal sealed interface AlarmActionIntent {
    data class Toggle(val id: String, val enabled: Boolean) : AlarmActionIntent
    data class SkipOnce(val id: String) : AlarmActionIntent
    data class TurnOff(val id: String) : AlarmActionIntent
    data class Snooze(val id: String) : AlarmActionIntent
    data class Stop(val id: String) : AlarmActionIntent
    data class RequestDelete(val id: String) : AlarmActionIntent
    data class Delete(val id: String) : AlarmActionIntent
    data object Undo : AlarmActionIntent
}

internal sealed interface AlarmActionEvent {
    data class AskDisable(val id: String) : AlarmActionEvent
    data class ConfirmDelete(val id: String) : AlarmActionEvent
    data class Rearm(val id: String) : AlarmActionEvent
    data class Failure(val failure: RemoteFailure) : AlarmActionEvent, DeliveredWhenStarted
    data class Scheduled(val now: Instant, val trigger: Instant) : AlarmActionEvent, DeliveredWhenStarted
}

internal data class DeletedAlarm(val alarm: Schedule, val restoreKey: String, val failure: RemoteFailure? = null)

internal class AlarmActions(
    private val repository: AlarmRepository,
    private val snoozeAlarm: SnoozeAlarm,
    private val restoreAlarm: RestoreAlarm,
    private val scope: CoroutineScope,
    private val emit: (AlarmActionEvent) -> Unit,
    private val undo: UndoWindow<DeletedAlarm>? = null,
    private val now: () -> Instant = Instant::now,
    private val zone: () -> ZoneId = ZoneId::systemDefault,
) {
    private val runner = ExclusiveActions(scope) { emit(AlarmActionEvent.Failure(it)) }

    fun handle(intent: AlarmActionIntent) {
        when (intent) {
            is AlarmActionIntent.Toggle -> toggle(intent.id, intent.enabled)
            is AlarmActionIntent.SkipOnce -> run(intent.id) { repository.skipNextOccurrence(it) }
            is AlarmActionIntent.TurnOff -> run(intent.id) { repository.setEnabled(it, false) }
            is AlarmActionIntent.Snooze -> run(intent.id) { snoozeAlarm(it) }
            is AlarmActionIntent.Stop -> runner.run("${intent.id}/stop", { repository.stop(intent.id) }) { }
            is AlarmActionIntent.RequestDelete -> emit(AlarmActionEvent.ConfirmDelete(intent.id))
            is AlarmActionIntent.Delete -> delete(intent.id)
            AlarmActionIntent.Undo -> restore()
        }
    }

    private fun toggle(id: String, enabled: Boolean) {
        val alarm = repository[id] ?: return
        when {
            enabled && alarm.isPastOneShot(now(), zone()) -> emit(AlarmActionEvent.Rearm(id))
            enabled -> runner.run(id, { repository.setEnabled(id, true) }, ::announce)
            alarmDisableChoice(alarm) == AlarmDisableChoice.DISABLE -> run(id) { repository.setEnabled(it, false) }
            else -> emit(AlarmActionEvent.AskDisable(id))
        }
    }

    private fun announce(alarm: Schedule) {
        val at = now()
        alarm.nextTrigger(at, zone())?.let { emit(AlarmActionEvent.Scheduled(at, it)) }
    }

    private fun delete(id: String) {
        val alarm = repository[id] ?: return
        runner.run(id, { repository.delete(id) }) { undo?.open(DeletedAlarm(alarm, UUID.randomUUID().toString())) }
    }

    private fun restore() {
        val deleted = undo?.take() ?: return
        scope.launch {
            val result = restoreAlarm(deleted.alarm, deleted.restoreKey)
            if (result is Outcome.Failure) undo.open(deleted.copy(failure = result.failure))
        }
    }

    private fun run(id: String, action: suspend (String) -> Outcome<Schedule>) {
        runner.run(id, { action(id) }) { }
    }
}

internal data class AlarmActionsState(
    val undo: DeletedAlarm? = null,
)

internal class AlarmsActionsViewModel(
    repository: AlarmRepository,
    snoozeAlarm: SnoozeAlarm,
    restoreAlarm: RestoreAlarm,
) : StateViewModel<AlarmActionsState, AlarmActionIntent, AlarmActionEvent>(AlarmActionsState()) {
    private val window = UndoWindow<DeletedAlarm>(viewModelScope)
    private val actions = AlarmActions(repository, snoozeAlarm, restoreAlarm, viewModelScope, ::emit, window)

    init {
        window.pending.onEach { updateState { copy(undo = it) } }.launchIn(viewModelScope)
    }

    override fun handle(intent: AlarmActionIntent) = actions.handle(intent)
}

@ContributesIntoMap(AppScope::class, binding = binding<ViewModelSource>())
@ClassKey(AlarmsActionsViewModel::class)
@Inject
class AlarmsActionsViewModelSource internal constructor(
    private val scope: AlarmsFeatureScope,
) : ViewModelSource {
    override fun create(): ViewModel = scope.viewModel { AlarmsActionsViewModel(it.repository, it.snoozeAlarm, it.restoreAlarm) }
}

internal class AlarmPrompts(
    private val fragment: BaseFragment<*>,
    private val dispatch: (AlarmActionIntent) -> Unit,
) {
    fun show(event: AlarmActionEvent) {
        when (event) {
            is AlarmActionEvent.AskDisable -> askDisable(event.id)
            is AlarmActionEvent.ConfirmDelete -> confirmDelete(event.id)
            is AlarmActionEvent.Rearm ->
                fragment.requireNavigator().open(Route.Screen(AlarmEditorDestination(event.id, rearm = true)))
            is AlarmActionEvent.Failure -> fragment.showFailure(event.failure)
            is AlarmActionEvent.Scheduled -> Notices.show(
                fragment.requireView(),
                AlarmCountdownText.notice(fragment.resources, event.now, event.trigger),
            )
        }
    }

    private fun askDisable(id: String) {
        MaterialAlertDialogBuilder(fragment.requireContext())
            .setTitle(R.string.alarms_disable_title)
            .setMessage(R.string.alarms_disable_message)
            .setNeutralButton(R.string.alarms_disable_skip_once) { _, _ -> dispatch(AlarmActionIntent.SkipOnce(id)) }
            .setPositiveButton(R.string.alarms_disable_turn_off) { _, _ -> dispatch(AlarmActionIntent.TurnOff(id)) }
            .setNegativeButton(DesignR.string.ds_action_cancel, null)
            .show()
    }

    private fun confirmDelete(id: String) {
        fragment.confirm(R.string.alarms_delete_confirm, DesignR.string.ds_action_delete, DesignR.string.ds_action_cancel) {
            dispatch(AlarmActionIntent.Delete(id))
        }
    }
}
