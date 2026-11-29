package dev.proflyder.home.feature.assistant.presentation

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.navigation.Destination
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.network.AssistantSwitch
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.ui.ViewModelSource
import dev.proflyder.home.feature.assistant.AssistantPanelPart
import dev.proflyder.home.feature.assistant.AssistantPanelRepository
import dev.proflyder.home.feature.assistant.AssistantPanelState
import dev.proflyder.home.feature.assistant.Loaded
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.runningFold

internal data class AssistantPanelUiState(
    val panel: AssistantPanelState = AssistantPanelState(),
    val assistants: AssistantChoice = AssistantChoice(),
)

internal sealed interface AssistantPanelIntent {
    data class Refresh(val panel: AssistantPanelPart) : AssistantPanelIntent
    data class Open(val destination: Destination) : AssistantPanelIntent
    data class SelectAssistant(val id: String) : AssistantPanelIntent
}

internal sealed interface AssistantPanelEvent {
    data class RefreshFailed(val failure: RemoteFailure) : AssistantPanelEvent
    data class OpenRoute(val route: Route) : AssistantPanelEvent
}

internal fun AssistantPanelState.of(panel: AssistantPanelPart): Loaded<*> = when (panel) {
    AssistantPanelPart.AGENTS -> agents
    AssistantPanelPart.REPORTS -> reports
    AssistantPanelPart.VOICE -> voice
    AssistantPanelPart.TOOLSETS -> toolsets
    AssistantPanelPart.SKILLS -> skills
}

@Inject
internal class AssistantPanelViewModel(
    private val repository: AssistantPanelRepository,
    private val assistants: AssistantSwitch,
) : StateViewModel<AssistantPanelUiState, AssistantPanelIntent, AssistantPanelEvent>(AssistantPanelUiState(repository.state.value)) {
    init {
        assistants.choice.onEach { updateState { copy(assistants = it) } }.launchIn(viewModelScope)
        assistants.refresh()
        repository.state
            .runningFold(repository.state.value to repository.state.value) { (_, previous), next -> previous to next }
            .onEach { (previous, next) -> publish(previous, next) }
            .launchIn(viewModelScope)
    }

    override fun handle(intent: AssistantPanelIntent) {
        when (intent) {
            is AssistantPanelIntent.Refresh -> repository.refresh(intent.panel)
            is AssistantPanelIntent.Open -> emit(AssistantPanelEvent.OpenRoute(Route.Screen(intent.destination)))
            is AssistantPanelIntent.SelectAssistant -> assistants.select(intent.id)
        }
    }

    private fun publish(previous: AssistantPanelState, next: AssistantPanelState) {
        updateState { copy(panel = next) }
        AssistantPanelPart.entries
            .mapNotNull { panel -> failedRefresh(previous.of(panel), next.of(panel)) }
            .forEach { emit(AssistantPanelEvent.RefreshFailed(it)) }
    }

    private fun failedRefresh(previous: Loaded<*>, next: Loaded<*>): RemoteFailure? =
        next.failure?.takeIf { previous.loading && !next.loading && next.value != null }
}

@ContributesIntoMap(AppScope::class, binding = binding<ViewModelSource>())
@ClassKey(AssistantPanelViewModel::class)
@Inject
class AssistantPanelViewModelSource internal constructor(
    private val viewModel: () -> AssistantPanelViewModel,
) : ViewModelSource {
    override fun create(): ViewModel = viewModel()
}
