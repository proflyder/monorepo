package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.AssistantPanelAgents
import dev.proflyder.home.core.model.AssistantPanelReports
import dev.proflyder.home.core.model.AssistantPanelSkills
import dev.proflyder.home.core.model.AssistantPanelToolsets
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.VoiceStatus

interface AssistantPanelClient {
    suspend fun agents(): Outcome<AssistantPanelAgents>
    suspend fun reports(): Outcome<AssistantPanelReports>
    suspend fun voice(): Outcome<VoiceStatus>
    suspend fun skills(): Outcome<AssistantPanelSkills>
    suspend fun toolsets(): Outcome<AssistantPanelToolsets>
}
