package dev.proflyder.home.feature.hermes.presentation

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
import dev.proflyder.home.feature.hermes.HermesPanel
import dev.proflyder.home.feature.hermes.HermesReportDestination
import dev.proflyder.home.feature.hermes.HermesSectionDestination
import dev.proflyder.home.feature.hermes.HermesToolsetDestination
import dev.proflyder.home.feature.hermes.impl.databinding.FragmentHermesBinding

internal abstract class HermesScreenFragment :
    ScreenFragment<FragmentHermesBinding, HermesUiState, HermesIntent, HermesEvent>(FragmentHermesBinding.Companion::inflate) {
    override val viewModel: HermesViewModel by screenViewModel()

    private val adapter by lazy { HermesAdapter(IntentAdapterCallback(::dispatch, ::rowIntent)) }

    protected abstract val panel: HermesPanel?

    protected abstract fun rows(rows: HermesRows, state: HermesUiState): List<HermesRow>

    override fun onViewReady(binding: FragmentHermesBinding, savedInstanceState: Bundle?) {
        binding.hermesList.adapter = adapter
        binding.hermesList.addFullWidthRows()
        binding.hermesRefresh.isEnabled = panel != null
        binding.hermesRefresh.setupPullToRefresh(binding.hermesList) { refresh() }
        binding.hermesRetry.setOnClickListener { refresh() }
        render({ rows(HermesRows(requireContext()), it) }) { adapter.submitList(it) }
        render(::status, ::renderStatus)
        refresh()
    }

    private fun refresh() {
        panel?.let { dispatch(HermesIntent.Refresh(it)) }
    }

    private fun rowIntent(row: HermesRow): HermesIntent? = when (row) {
        is HermesRow.Entry -> row.target?.let(HermesIntent::Open)
        is HermesRow.Assistants -> row.ids.getOrNull(row.selected)?.let(HermesIntent::SelectAssistant)
        is HermesRow.Header, is HermesRow.Note, is HermesRow.Body -> null
    }

    private fun status(state: HermesUiState): HermesStatus {
        val loaded = panel?.let(state.hermes::of)
        return HermesStatus(loaded?.loading == true, loaded?.failure, loaded == null || loaded.value != null)
    }

    private fun renderStatus(status: HermesStatus) = with(binding) {
        hermesRefresh.isRefreshing = status.loading && status.hasValue
        hermesProgress.setVisible(status.loading && !status.hasValue)
        hermesError.setVisible(!status.loading && !status.hasValue && status.failure != null)
        hermesErrorText.text = status.failure?.userMessage(requireContext())
    }

    override fun onEvent(event: HermesEvent) {
        when (event) {
            is HermesEvent.RefreshFailed -> showFailure(event.failure)
            is HermesEvent.OpenRoute -> navigate(event.route)
        }
    }

    override fun onBindingDestroyed() {
        binding.hermesList.adapter = null
    }
}

internal class HermesOverviewFragment : HermesScreenFragment() {
    override val panel: HermesPanel? = null

    override fun rows(rows: HermesRows, state: HermesUiState): List<HermesRow> = rows.overview(state.assistants)
}

internal class HermesSectionFragment : HermesScreenFragment() {
    private val destination by destination(HermesSectionDestination)

    private val section: HermesSection get() = destination?.section ?: HermesSection.AGENTS

    override val panel: HermesPanel get() = section.panel

    override fun rows(rows: HermesRows, state: HermesUiState): List<HermesRow> = rows.section(section, state.hermes)
}

internal class HermesReportFragment : HermesScreenFragment() {
    private val destination by destination(HermesReportDestination)

    override val panel: HermesPanel = HermesPanel.REPORTS

    override fun rows(rows: HermesRows, state: HermesUiState): List<HermesRow> =
        rows.report(state.hermes.reports.value?.reports?.firstOrNull { it.id == destination?.id })
}

internal class HermesToolsetFragment : HermesScreenFragment() {
    private val destination by destination(HermesToolsetDestination)

    override val panel: HermesPanel = HermesPanel.TOOLSETS

    override fun rows(rows: HermesRows, state: HermesUiState): List<HermesRow> =
        rows.toolset(state.hermes.toolsets.value?.named(destination?.name.orEmpty()))
}

internal data class HermesStatus(val loading: Boolean, val failure: RemoteFailure?, val hasValue: Boolean)
