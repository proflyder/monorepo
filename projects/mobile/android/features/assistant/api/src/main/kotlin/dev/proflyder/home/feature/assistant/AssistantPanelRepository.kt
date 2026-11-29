package dev.proflyder.home.feature.assistant

import dev.proflyder.home.core.model.AssistantPanelAgents
import dev.proflyder.home.core.model.AssistantPanelReports
import dev.proflyder.home.core.model.AssistantPanelSkills
import dev.proflyder.home.core.model.AssistantPanelToolsets
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.VoiceStatus
import kotlinx.coroutines.flow.StateFlow

enum class AssistantPanelPart {
    AGENTS,
    REPORTS,
    VOICE,
    TOOLSETS,
    SKILLS,
}

data class Loaded<T : Any>(
    val loading: Boolean = false,
    val value: T? = null,
    val failure: RemoteFailure? = null,
)

data class AssistantPanelState(
    val agents: Loaded<AssistantPanelAgents> = Loaded(),
    val reports: Loaded<AssistantPanelReports> = Loaded(),
    val voice: Loaded<VoiceStatus> = Loaded(),
    val toolsets: Loaded<AssistantPanelToolsets> = Loaded(),
    val skills: Loaded<AssistantPanelSkills> = Loaded(),
)

interface AssistantPanelRepository {
    val state: StateFlow<AssistantPanelState>

    fun refresh(panel: AssistantPanelPart)
}
