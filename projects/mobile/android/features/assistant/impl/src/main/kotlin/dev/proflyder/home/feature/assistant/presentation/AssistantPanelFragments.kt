package dev.proflyder.home.feature.assistant.presentation

import android.os.Bundle
import dev.proflyder.home.core.designsystem.list.addFullWidthRows
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.navigation.destination
import dev.proflyder.home.core.presentation.IntentAdapterCallback
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.screenViewModel
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.core.ui.setupPullToRefresh
import dev.proflyder.home.core.ui.userMessage
import dev.proflyder.home.feature.assistant.AssistantPanelPart
import dev.proflyder.home.feature.assistant.AssistantPanelReportDestination
import dev.proflyder.home.feature.assistant.AssistantPanelSectionDestination
import dev.proflyder.home.feature.assistant.AssistantPanelToolsetDestination
import dev.proflyder.home.feature.assistant.impl.databinding.FragmentAssistantPanelBinding

internal abstract class AssistantPanelScreenFragment :
    ScreenFragment<FragmentAssistantPanelBinding, AssistantPanelUiState, AssistantPanelIntent, AssistantPanelEvent>(FragmentAssistantPanelBinding.Companion::inflate) {
    override val viewModel: AssistantPanelViewModel by screenViewModel()

    private val adapter by lazy { AssistantPanelAdapter(IntentAdapterCallback(::dispatch, ::rowIntent)) }

    protected abstract val panel: AssistantPanelPart?

    protected abstract fun rows(rows: AssistantPanelRows, state: AssistantPanelUiState): List<AssistantPanelRow>

    override fun onViewReady(binding: FragmentAssistantPanelBinding, savedInstanceState: Bundle?) {
        binding.assistantPanelList.adapter = adapter
        binding.assistantPanelList.addFullWidthRows()
        binding.assistantPanelRefresh.isEnabled = panel != null
        binding.assistantPanelRefresh.setupPullToRefresh(binding.assistantPanelList) { refresh() }
        binding.assistantPanelRetry.setOnClickListener { refresh() }
        render({ rows(AssistantPanelRows(requireContext()), it) }) { adapter.submitList(it) }
        render(::status, ::renderStatus)
        refresh()
    }

    private fun refresh() {
        panel?.let { dispatch(AssistantPanelIntent.Refresh(it)) }
    }

    private fun rowIntent(row: AssistantPanelRow): AssistantPanelIntent? = when (row) {
        is AssistantPanelRow.Entry -> row.target?.let(AssistantPanelIntent::Open)
        is AssistantPanelRow.Assistants -> row.ids.getOrNull(row.selected)?.let(AssistantPanelIntent::SelectAssistant)
        is AssistantPanelRow.Header, is AssistantPanelRow.Note, is AssistantPanelRow.Body -> null
    }

    private fun status(state: AssistantPanelUiState): AssistantPanelStatus {
        val loaded = panel?.let(state.panel::of)
        return AssistantPanelStatus(loaded?.loading == true, loaded?.failure, loaded == null || loaded.value != null)
    }

    private fun renderStatus(status: AssistantPanelStatus) = with(binding) {
        assistantPanelRefresh.isRefreshing = status.loading && status.hasValue
        assistantPanelProgress.setVisible(status.loading && !status.hasValue)
        assistantPanelError.setVisible(!status.loading && !status.hasValue && status.failure != null)
        assistantPanelErrorText.text = status.failure?.userMessage(requireContext())
    }

    override fun onEvent(event: AssistantPanelEvent) {
        when (event) {
            is AssistantPanelEvent.RefreshFailed -> showFailure(event.failure)
            is AssistantPanelEvent.OpenRoute -> navigate(event.route)
        }
    }

    override fun onBindingDestroyed() {
        binding.assistantPanelList.adapter = null
    }
}

internal class AssistantPanelOverviewFragment : AssistantPanelScreenFragment() {
    override val panel: AssistantPanelPart? = null

    override fun rows(rows: AssistantPanelRows, state: AssistantPanelUiState): List<AssistantPanelRow> = rows.overview(state.assistants)
}

internal class AssistantPanelSectionFragment : AssistantPanelScreenFragment() {
    private val destination by destination(AssistantPanelSectionDestination)

    private val section: AssistantPanelSection get() = destination?.section ?: AssistantPanelSection.AGENTS

    override val panel: AssistantPanelPart get() = section.panel

    override fun rows(rows: AssistantPanelRows, state: AssistantPanelUiState): List<AssistantPanelRow> = rows.section(section, state.panel)
}

internal class AssistantPanelReportFragment : AssistantPanelScreenFragment() {
    private val destination by destination(AssistantPanelReportDestination)

    override val panel: AssistantPanelPart = AssistantPanelPart.REPORTS

    override fun rows(rows: AssistantPanelRows, state: AssistantPanelUiState): List<AssistantPanelRow> =
        rows.report(state.panel.reports.value?.reports?.firstOrNull { it.id == destination?.id })
}

internal class AssistantPanelToolsetFragment : AssistantPanelScreenFragment() {
    private val destination by destination(AssistantPanelToolsetDestination)

    override val panel: AssistantPanelPart = AssistantPanelPart.TOOLSETS

    override fun rows(rows: AssistantPanelRows, state: AssistantPanelUiState): List<AssistantPanelRow> =
        rows.toolset(state.panel.toolsets.value?.named(destination?.name.orEmpty()))
}

internal data class AssistantPanelStatus(val loading: Boolean, val failure: RemoteFailure?, val hasValue: Boolean)
