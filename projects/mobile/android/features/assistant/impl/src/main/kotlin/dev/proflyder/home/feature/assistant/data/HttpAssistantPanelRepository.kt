package dev.proflyder.home.feature.assistant.data

import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.network.AssistantSwitch
import dev.proflyder.home.core.network.AssistantPanelClient
import dev.proflyder.home.feature.assistant.AssistantPanelPart
import dev.proflyder.home.feature.assistant.AssistantPanelRepository
import dev.proflyder.home.feature.assistant.AssistantPanelState
import dev.proflyder.home.feature.assistant.Loaded
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import java.util.EnumMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class HttpAssistantPanelRepository(
    private val client: AssistantPanelClient,
    private val scope: CoroutineScope,
    assistants: AssistantSwitch,
) : AssistantPanelRepository {
    private val current = MutableStateFlow(AssistantPanelState())
    private val jobs = EnumMap<AssistantPanelPart, Job>(AssistantPanelPart::class.java)

    init {
        assistants.choice
            .map { it.selectedId }
            .distinctUntilChanged()
            .drop(1)
            .onEach { reset() }
            .launchIn(scope)
    }

    private fun reset() {
        jobs.values.forEach(Job::cancel)
        jobs.clear()
        current.value = AssistantPanelState()
    }

    override val state: StateFlow<AssistantPanelState> = current.asStateFlow()

    override fun refresh(panel: AssistantPanelPart) {
        jobs[panel]?.cancel()
        jobs[panel] = when (panel) {
            AssistantPanelPart.AGENTS -> load(AssistantPanelState::agents, { copy(agents = it) }, client::agents)
            AssistantPanelPart.REPORTS -> load(AssistantPanelState::reports, { copy(reports = it) }, client::reports)
            AssistantPanelPart.VOICE -> load(AssistantPanelState::voice, { copy(voice = it) }, client::voice)
            AssistantPanelPart.TOOLSETS -> load(AssistantPanelState::toolsets, { copy(toolsets = it) }, client::toolsets)
            AssistantPanelPart.SKILLS -> load(AssistantPanelState::skills, { copy(skills = it) }, client::skills)
        }
    }

    private fun <T : Any> load(
        select: (AssistantPanelState) -> Loaded<T>,
        replace: AssistantPanelState.(Loaded<T>) -> AssistantPanelState,
        fetch: suspend () -> Outcome<T>,
    ): Job = scope.launch {
        current.update { it.replace(select(it).copy(loading = true)) }
        val result = fetch()
        current.update { it.replace(select(it).applied(result)) }
    }
}

internal fun <T : Any> Loaded<T>.applied(result: Outcome<T>): Loaded<T> = when (result) {
    is Outcome.Success -> Loaded(loading = false, value = result.value, failure = null)
    is Outcome.Failure -> copy(loading = false, failure = result.failure)
}
