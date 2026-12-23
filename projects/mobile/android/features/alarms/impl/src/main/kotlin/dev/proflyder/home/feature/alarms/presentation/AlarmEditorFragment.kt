package dev.proflyder.home.feature.alarms.presentation

import dev.proflyder.home.core.presentation.bindSwitch
import dev.proflyder.home.core.presentation.bindText
import android.os.Bundle
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.RepeatKind
import dev.proflyder.home.core.presentation.RouteNotice
import dev.proflyder.home.core.navigation.destination
import dev.proflyder.home.core.presentation.FlowKey
import dev.proflyder.home.core.presentation.FlowMember
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.flowViewModel
import dev.proflyder.home.feature.alarms.AlarmEditorDestination
import dev.proflyder.home.core.presentation.showNotice
import dev.proflyder.home.core.presentation.EditorStatus
import dev.proflyder.home.core.ui.injectedViewModels
import dev.proflyder.home.core.ui.ContentInsets
import dev.proflyder.home.core.ui.DatePickerHost
import dev.proflyder.home.core.ui.TimePickerHost
import dev.proflyder.home.core.ui.pinAboveKeyboard
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.core.ui.userMessage
import dev.proflyder.home.feature.alarms.ALARM_QUICK_OFFSETS_MINUTES
import dev.proflyder.home.feature.alarms.impl.R
import dev.proflyder.home.feature.alarms.impl.databinding.FragmentAlarmEditorBinding
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.util.Locale

internal class AlarmEditorFragment :
    ScreenFragment<FragmentAlarmEditorBinding, AlarmEditorUiState, AlarmEditorIntent, AlarmEditorEvent>(
        FragmentAlarmEditorBinding.Companion::inflate,
    ),
    FlowMember {
    override val flow: FlowKey = AlarmsFlow

    override val viewModel: AlarmEditorViewModel by injectedViewModels()

    private val actions: AlarmsActionsViewModel by flowViewModel()

    private val route: AlarmEditorDestination? by destination(AlarmEditorDestination)

    private lateinit var timePicker: TimePickerHost

    private lateinit var datePicker: DatePickerHost

    override fun onScreenCreate(savedInstanceState: Bundle?) {
        timePicker = TimePickerHost(childFragmentManager, "alarm_time") { hour, minute -> dispatch(AlarmEditorIntent.SetTime(hour, minute)) }
        datePicker = DatePickerHost(childFragmentManager, "alarm_date") { dispatch(AlarmEditorIntent.SetDate(it)) }
        onResult(AlarmRepeatChosen) { AlarmEditorIntent.SetRepeat(it.repeat, it.days) }
        attach(actions, AlarmPrompts(this, actions::dispatch)::show)
    }

    override fun contentInsets(): ContentInsets = ContentInsets(bottom = false)

    override fun onViewReady(binding: FragmentAlarmEditorBinding, savedInstanceState: Bundle?) {
        binding.alarmEditorSaveBar.pinAboveKeyboard(binding.alarmEditorScroll)
        val label = bindText(binding.alarmEditorLabel, AlarmEditorIntent::SetLabel)
        val enabled = bindSwitch(binding.alarmEditorEnabled, AlarmEditorIntent::SetEnabled)
        bindClicks(binding)
        render(AlarmEditorUiState::label, label::render)
        render(AlarmEditorUiState::enabled, enabled::render)
        render({ it.hour to it.minute }) { (hour, minute) -> renderTime(hour, minute) }
        render({ it.repeat to it.weekdays }) { (repeat, days) -> renderRepeat(repeat, days) }
        render(AlarmEditorUiState::onceDate, ::renderDate)
        render(AlarmEditorUiState::editing) { binding.alarmEditorDelete.setVisible(it) }
        render(AlarmEditorUiState::status, ::renderStatus)
        render({ it.status.error to it.conflict }) { (failure, conflict) -> renderError(failure, conflict) }
    }

    private fun bindClicks(binding: FragmentAlarmEditorBinding) {
        binding.alarmEditorTime.setOnClickListener { dispatch(AlarmEditorIntent.PickTime) }
        val chips = listOf(
            binding.quickOffset15,
            binding.quickOffset30,
            binding.quickOffset60,
            binding.quickOffset90,
            binding.quickOffset120,
        )
        chips.zip(ALARM_QUICK_OFFSETS_MINUTES).forEach { (chip, minutes) ->
            chip.setOnClickListener { dispatch(AlarmEditorIntent.QuickOffset(minutes)) }
        }
        binding.alarmEditorRepeatRow.setOnClickListener { dispatch(AlarmEditorIntent.PickRepeat) }
        binding.alarmEditorDateRow.setOnClickListener { dispatch(AlarmEditorIntent.PickDate) }
        binding.alarmEditorSave.setOnClickListener { dispatch(AlarmEditorIntent.Save) }
        binding.alarmEditorDelete.setOnClickListener { route?.alarmId?.let { actions.dispatch(AlarmActionIntent.RequestDelete(it)) } }
    }

    private fun renderTime(hour: Int, minute: Int) {
        binding.alarmEditorTime.text = String.format(Locale.ROOT, "%02d:%02d", hour, minute)
    }

    private fun renderRepeat(repeat: RepeatKind, days: Set<Int>) {
        binding.alarmEditorRepeatValue.text = AlarmFormat.repeatValue(requireContext(), repeat, days)
        binding.alarmEditorDateRow.setVisible(repeat == RepeatKind.ONCE)
    }

    private fun renderDate(onceDate: LocalDate?) {
        val date = onceDate ?: LocalDate.now()
        binding.alarmEditorDateValue.text = date.format(DateTimeFormatter.ofPattern("EEE d MMM yyyy", Locale.getDefault()))
    }

    private fun renderStatus(status: EditorStatus) = with(binding) {
        alarmEditorSave.isEnabled = status.idle
        alarmEditorDelete.isEnabled = status.idle
        alarmEditorProgress.setVisible(status.busy)
    }

    private fun renderError(failure: RemoteFailure?, conflict: Boolean) = with(binding) {
        alarmEditorError.setVisible(failure != null)
        alarmEditorError.text = if (conflict) getString(R.string.alarms_editor_conflict) else failure?.userMessage(requireContext())
    }

    override fun onEvent(event: AlarmEditorEvent) {
        when (event) {
            is AlarmEditorEvent.PickTime -> timePicker.show(event.hour, event.minute)
            is AlarmEditorEvent.PickDate -> datePicker.show(event.selected, LocalDate.now())
            is AlarmEditorEvent.PickRepeat -> openRepeatSheet(event.repeat, event.days)
            is AlarmEditorEvent.Completed -> complete(event.notice, event.countdown)
            is AlarmEditorEvent.OpenRoute -> navigate(event.route)
        }
    }

    private fun openRepeatSheet(repeat: RepeatKind, days: Set<Int>) {
        if (childFragmentManager.findFragmentByTag(AlarmRepeatSheet.TAG) != null) return
        AlarmRepeatSheet.create(repeat, days).show(childFragmentManager, AlarmRepeatSheet.TAG)
    }

    private fun complete(notice: RouteNotice, countdown: AlarmEditorCountdown?) {
        val message = countdown?.let { AlarmCountdownText.notice(resources, it.now, it.trigger) } ?: getString(notice.message)
        showNotice(notice, message)
        dispatch(AlarmEditorIntent.CompletionShown)
    }
}
