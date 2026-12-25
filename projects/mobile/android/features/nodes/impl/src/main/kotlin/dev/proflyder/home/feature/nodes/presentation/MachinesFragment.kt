package dev.proflyder.home.feature.nodes.presentation

import android.os.Bundle
import dev.proflyder.home.core.designsystem.list.addFullWidthRows
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.screenViewModel
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.core.ui.setupPullToRefresh
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.impl.databinding.FragmentMachinesBinding

internal class MachinesFragment :
    ScreenFragment<FragmentMachinesBinding, MachinesUiState, MachinesIntent, MachinesEvent>(FragmentMachinesBinding.Companion::inflate) {
    override val viewModel: MachinesViewModel by screenViewModel()

    private val adapter = NodeRowsAdapter(::dispatch)
    private val rows by lazy { MachineRows(NodeTexts(requireContext())) }

    override fun onViewReady(binding: FragmentMachinesBinding, savedInstanceState: Bundle?) {
        binding.machinesList.adapter = adapter
        binding.machinesList.addFullWidthRows()
        binding.machinesRefresh.setupPullToRefresh(binding.machinesList) { dispatch(MachinesIntent.Refresh) }
        binding.machinesEmpty.action.setOnClickListener { dispatch(MachinesIntent.Add) }
    }

    override fun render(state: MachinesUiState) = with(binding) {
        adapter.submitList(rows.of(state))
        machinesRefresh.isRefreshing = state.isRefreshing
        machinesProgress.setVisible(state.nodes == null)
        machinesEmpty.setVisible(state.nodes?.isEmpty() == true)
    }

    override fun onBindingDestroyed() {
        binding.machinesList.adapter = null
    }

    override fun onEvent(event: MachinesEvent) = when (event) {
        is MachinesEvent.OpenRoute -> navigate(event.route)
        MachinesEvent.ConfirmStop -> confirmStop()
        MachinesEvent.AllStopped -> showMessage(R.string.nodes_stopped)
    }

    private fun confirmStop() =
        confirm(R.string.nodes_stop_all_question, R.string.nodes_stop_yes, dev.proflyder.home.core.designsystem.R.string.ds_action_cancel) {
            dispatch(MachinesIntent.StopAll)
        }
}
