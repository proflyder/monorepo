package dev.proflyder.home.feature.system.presentation

import android.os.Bundle
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.navigation.destination
import dev.proflyder.home.core.presentation.IntentAdapterCallback
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.screenViewModel
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.core.ui.setupPullToRefresh
import dev.proflyder.home.core.ui.userMessage
import dev.proflyder.home.feature.system.SystemDetailDestination
import dev.proflyder.home.feature.system.SystemState
import dev.proflyder.home.feature.system.impl.databinding.FragmentSystemBinding

internal abstract class SystemScreenFragment :
    ScreenFragment<FragmentSystemBinding, SystemUiState, SystemIntent, SystemEvent>(FragmentSystemBinding.Companion::inflate) {
    override val viewModel: SystemViewModel by screenViewModel()

    private val adapter by lazy { SystemAdapter(IntentAdapterCallback(::dispatch, ::rowIntent)) }

    abstract fun rows(state: SystemUiState): List<SystemRow>

    override fun onViewReady(binding: FragmentSystemBinding, savedInstanceState: Bundle?) {
        binding.systemList.adapter = adapter
        binding.systemRefresh.setupPullToRefresh(binding.systemList) { dispatch(SystemIntent.Refresh) }
        binding.systemRetry.setOnClickListener { dispatch(SystemIntent.Refresh) }
        render(::rows) { rows -> adapter.submitList(rows) }
        render(::statusOf, ::renderStatus)
    }

    private fun statusOf(state: SystemUiState): SystemStatus = SystemStatus.of(state.system, rows(state).isNotEmpty())

    private fun rowIntent(row: SystemRow): SystemIntent? = when (row) {
        is SystemRow.Card -> SystemIntent.OpenSection(row.section)
        is SystemRow.Link -> SystemIntent.OpenLink(row.route)
        else -> null
    }

    override fun onBindingDestroyed() {
        binding.systemList.adapter = null
    }

    private fun renderStatus(status: SystemStatus) {
        binding.systemRefresh.isRefreshing = status.refreshing
        binding.systemProgress.setVisible(status.progress)
        binding.systemError.setVisible(status.error != null)
        binding.systemErrorText.text = status.error?.userMessage(requireContext())
    }

    override fun onEvent(event: SystemEvent) {
        when (event) {
            is SystemEvent.RefreshFailed -> if (rows(viewModel.state.value).isNotEmpty()) showFailure(event.failure)
            is SystemEvent.OpenRoute -> navigate(event.route)
        }
    }
}

internal class SystemFragment : SystemScreenFragment() {
    override fun rows(state: SystemUiState): List<SystemRow> =
        SystemRows(requireContext()).overview(state.system, state.links)
}

internal class SystemHealthFragment : SystemScreenFragment() {
    override fun rows(state: SystemUiState): List<SystemRow> =
        SystemRows(requireContext()).health(state.system.snapshot)
}

internal class SystemDetailFragment : SystemScreenFragment() {
    private val destination by destination(SystemDetailDestination)

    override fun rows(state: SystemUiState): List<SystemRow> =
        SystemRows(requireContext()).detail(destination?.section ?: SystemSection.HOST, state.system.snapshot)
}

internal data class SystemStatus(val refreshing: Boolean, val progress: Boolean, val error: RemoteFailure?) {
    companion object {
        fun of(state: SystemState, hasRows: Boolean): SystemStatus {
            val waiting = !hasRows && state.loading && (state.error == null || state.refreshing)
            return SystemStatus(
                refreshing = hasRows && state.refreshing,
                progress = waiting,
                error = state.error.takeUnless { hasRows || waiting },
            )
        }
    }
}
