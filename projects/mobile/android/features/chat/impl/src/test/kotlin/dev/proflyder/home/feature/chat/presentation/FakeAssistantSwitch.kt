package dev.proflyder.home.feature.chat.presentation

import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.network.AssistantSwitch
import kotlinx.coroutines.flow.MutableStateFlow

internal class FakeAssistantSwitch : AssistantSwitch {
    override val choice = MutableStateFlow(AssistantChoice())
    var refreshes = 0

    override fun refresh() {
        refreshes += 1
    }

    override fun select(id: String) {
        choice.value = choice.value.copy(selectedId = id)
    }
}
