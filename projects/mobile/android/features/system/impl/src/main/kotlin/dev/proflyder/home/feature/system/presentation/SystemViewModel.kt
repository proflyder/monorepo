package dev.proflyder.home.feature.system.presentation

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.access.AppAccessSource
import dev.proflyder.home.core.access.administrator
import dev.proflyder.home.core.access.assistantAllowed
import dev.proflyder.home.core.access.owner
import dev.proflyder.home.core.access.secretsAllowed
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.ui.ViewModelSource
import dev.proflyder.home.feature.system.SystemDetailDestination
import dev.proflyder.home.feature.system.SystemRepository
import dev.proflyder.home.feature.system.SystemState
import dev.proflyder.home.feature.nodes.NodesPresence
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.runningFold

internal data class SystemUiState(
    val system: SystemState = SystemState(),
    val links: SystemLinks = SystemLinks(),
)

internal sealed interface SystemIntent {
    data object Refresh : SystemIntent
    data class OpenSection(val section: SystemSection) : SystemIntent
    data class OpenLink(val route: Route) : SystemIntent
}

internal sealed interface SystemEvent {
    data class RefreshFailed(val failure: RemoteFailure) : SystemEvent
    data class OpenRoute(val route: Route) : SystemEvent
}

@Inject
internal class SystemViewModel(
    private val repository: SystemRepository,
    access: AppAccessSource,
    nodes: NodesPresence,
) : StateViewModel<SystemUiState, SystemIntent, SystemEvent>(SystemUiState()) {
    init {
        combine(repository.state, access.state, nodes.enrolled) { state, accessState, hasNodes ->
            SystemUiState(
                system = state,
                links = SystemLinks(
                    access = accessState.administrator,
                    secrets = accessState.secretsAllowed,
                    assistant = accessState.assistantAllowed,
                    machines = accessState.owner || hasNodes,
                ),
            )
        }
            .runningFold(state.value to state.value) { (_, previous), next -> previous to next }
            .onEach { (previous, next) -> publish(previous, next) }
            .launchIn(viewModelScope)
    }

    override fun handle(intent: SystemIntent) {
        when (intent) {
            SystemIntent.Refresh -> repository.refresh()
            is SystemIntent.OpenSection ->
                emit(SystemEvent.OpenRoute(Route.Screen(SystemDetailDestination(intent.section))))
            is SystemIntent.OpenLink -> emit(SystemEvent.OpenRoute(intent.route))
        }
    }

    private fun publish(previous: SystemUiState, next: SystemUiState) {
        updateState { next }
        val finished = previous.system.refreshing && !next.system.refreshing
        next.system.error?.takeIf { finished }?.let { emit(SystemEvent.RefreshFailed(it)) }
    }
}

@ContributesIntoMap(AppScope::class, binding = binding<ViewModelSource>())
@ClassKey(SystemViewModel::class)
@Inject
class SystemViewModelSource internal constructor(
    private val viewModel: () -> SystemViewModel,
) : ViewModelSource {
    override fun create(): ViewModel = viewModel()
}
