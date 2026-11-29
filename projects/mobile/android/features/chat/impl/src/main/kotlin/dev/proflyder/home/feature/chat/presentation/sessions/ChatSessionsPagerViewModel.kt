package dev.proflyder.home.feature.chat.presentation.sessions

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.network.AssistantSwitch
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.ui.SavedStateViewModelFactory
import dev.proflyder.home.feature.chat.data.ChatComponents
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach

internal data class ChatPagerUiState(val choice: AssistantChoice = AssistantChoice()) {
    val pages: List<String?> get() = choice.instances.map { it.id }.ifEmpty { listOf(choice.selectedId) }

    val selectedIndex: Int get() = pages.indexOf(choice.selectedId).coerceAtLeast(0)

    val tabs: List<String> get() = choice.instances.takeIf { choice.switchable }?.map { it.title }.orEmpty()
}

internal sealed interface ChatPagerIntent {
    data class Select(val index: Int) : ChatPagerIntent
}

internal class ChatSessionsPagerViewModel(
    private val assistants: AssistantSwitch,
) : StateViewModel<ChatPagerUiState, ChatPagerIntent, Nothing>(ChatPagerUiState(assistants.choice.value)) {
    init {
        assistants.choice.onEach { updateState { copy(choice = it) } }.launchIn(viewModelScope)
        assistants.refresh()
    }

    override fun handle(intent: ChatPagerIntent) {
        when (intent) {
            is ChatPagerIntent.Select -> currentState.choice.instances.getOrNull(intent.index)?.let { assistants.select(it.id) }
        }
    }
}

@ContributesIntoMap(AppScope::class, binding = binding<SavedStateViewModelFactory>())
@ClassKey(ChatSessionsPagerViewModel::class)
@Inject
class ChatSessionsPagerViewModelSource internal constructor(
    private val components: ChatComponents,
) : SavedStateViewModelFactory {
    override fun create(savedState: SavedStateHandle): ViewModel = ChatSessionsPagerViewModel(components.assistants)
}
