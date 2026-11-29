package dev.proflyder.home.core.model

enum class AssistantPanelAgentStatus {
    RUNNING,
    WAITING,
    IDLE,
    FAILED,
    OTHER,
}

data class AssistantPanelAgent(
    val id: String,
    val title: String,
    val project: String,
    val status: AssistantPanelAgentStatus,
    val runtimeSeconds: Long?,
)

data class AssistantPanelAgents(val available: Boolean, val agents: List<AssistantPanelAgent>)

enum class AssistantPanelReportChannel {
    TELEGRAM,
    APP,
    VOICE,
    UNKNOWN,
}

data class AssistantPanelReport(
    val id: String,
    val channel: AssistantPanelReportChannel,
    val requestedAtUnix: Long,
    val completedAtUnix: Long?,
    val text: String,
    val failed: Boolean,
)

data class AssistantPanelReports(val available: Boolean, val reports: List<AssistantPanelReport>)

data class VoiceRequest(
    val id: String,
    val atUnix: Long,
    val text: String,
    val reply: String?,
    val latencyMs: Long?,
    val failed: Boolean,
)

enum class AssistantSignIn {
    SIGNED_IN,
    REQUIRED,
    FAILED,
    UNKNOWN,
}

data class AssistantMcpSignIn(val name: String, val state: AssistantSignIn)

data class AssistantAuth(val cli: AssistantSignIn, val mcp: List<AssistantMcpSignIn>)

data class VoiceStatus(
    val relayUp: Boolean,
    val assistantUp: Boolean,
    val assistantVersion: String,
    val agentMode: Boolean,
    val requestsAvailable: Boolean,
    val requests: List<VoiceRequest>,
    val auth: AssistantAuth? = null,
)

data class AssistantPanelSkill(
    val name: String,
    val description: String,
    val category: String?,
)

data class AssistantPanelSkills(
    val available: Boolean,
    val skills: List<AssistantPanelSkill>,
)

data class AssistantPanelToolset(
    val name: String,
    val label: String,
    val description: String,
    val enabled: Boolean,
    val configured: Boolean,
    val tools: List<String>,
)

data class AssistantPanelToolsets(
    val available: Boolean,
    val toolsets: List<AssistantPanelToolset>,
) {
    fun named(name: String): AssistantPanelToolset? = toolsets.firstOrNull { it.name == name }
}
