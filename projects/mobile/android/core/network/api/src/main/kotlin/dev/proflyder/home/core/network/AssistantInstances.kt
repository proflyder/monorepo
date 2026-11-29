package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.model.AssistantDirectory
import dev.proflyder.home.core.model.Outcome
import kotlinx.coroutines.flow.StateFlow

interface AssistantDirectoryClient {
    suspend fun directory(): Outcome<AssistantDirectory>
}

interface AssistantSwitch {
    val choice: StateFlow<AssistantChoice>

    fun refresh()

    fun select(id: String)
}
