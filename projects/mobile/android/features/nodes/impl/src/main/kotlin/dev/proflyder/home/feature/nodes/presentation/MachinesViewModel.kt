package dev.proflyder.home.feature.nodes.presentation

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.ui.ViewModelSource
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.access.NodeBoard
import dev.proflyder.home.feature.nodes.access.NodeSnapshot
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach

internal data class MachinesUiState(
    val nodes: List<NodeSnapshot>? = null,
    val nowNanos: Long = 0,
    val nowMillis: Long = 0,
    val isRefreshing: Boolean = false,
    val isStopping: Boolean = false,
    val notStopped: List<String> = emptyList(),
)

internal sealed interface MachinesIntent {
    data object Refresh : MachinesIntent
    data object Add : MachinesIntent
    data class Open(val nodeId: String) : MachinesIntent
    data object AskStopAll : MachinesIntent
    data object StopAll : MachinesIntent
}

internal sealed interface MachinesEvent {
    data class OpenRoute(val route: Route) : MachinesEvent
    data object ConfirmStop : MachinesEvent
    data object AllStopped : MachinesEvent
}

@Inject
internal class MachinesViewModel(
    private val board: NodeBoard,
    private val clock: Clock,
) : StateViewModel<MachinesUiState, MachinesIntent, MachinesEvent>(MachinesUiState()) {
    init {
        board.nodes.onEach(::show).launchIn(viewModelScope)
        viewModelScope.whileVisible(visibility, READ_PERIOD) { board.refreshAll() }
        viewModelScope.whileVisible(visibility, CLOCK_PERIOD) { show(board.nodes.value) }
    }

    override fun handle(intent: MachinesIntent) {
        when (intent) {
            MachinesIntent.Refresh -> refresh()
            MachinesIntent.Add -> emit(MachinesEvent.OpenRoute(Route.Link(NodesRoutes.ENROL)))
            is MachinesIntent.Open -> emit(MachinesEvent.OpenRoute(Route.Link(NodesRoutes.node(intent.nodeId))))
            MachinesIntent.AskStopAll -> emit(MachinesEvent.ConfirmStop)
            MachinesIntent.StopAll -> stopAll()
        }
    }

    private fun show(nodes: List<NodeSnapshot>?) =
        updateState { copy(nodes = nodes, nowNanos = clock.elapsedNanos(), nowMillis = clock.wallMillis()) }

    private fun refresh() {
        updateState { copy(isRefreshing = true) }
        launch {
            board.refreshAll()
            updateState { copy(isRefreshing = false) }
        }
    }

    private fun stopAll() {
        if (currentState.isStopping) return
        updateState { copy(isStopping = true, notStopped = emptyList()) }
        launch {
            val notStopped = board.lockAll()
            updateState { copy(isStopping = false, notStopped = notStopped) }
            if (notStopped.isEmpty()) emit(MachinesEvent.AllStopped)
        }
    }
}

@ContributesIntoMap(AppScope::class, binding = binding<ViewModelSource>())
@ClassKey(MachinesViewModel::class)
@Inject
class MachinesViewModelSource internal constructor(
    private val viewModel: () -> MachinesViewModel,
) : ViewModelSource {
    override fun create(): ViewModel = viewModel()
}
