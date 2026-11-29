package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.AssistantAuth
import dev.proflyder.home.core.model.AssistantMcpSignIn
import dev.proflyder.home.core.model.AssistantPanelAgent
import dev.proflyder.home.core.model.AssistantPanelAgentStatus
import dev.proflyder.home.core.model.AssistantPanelAgents
import dev.proflyder.home.core.model.AssistantPanelReport
import dev.proflyder.home.core.model.AssistantPanelReportChannel
import dev.proflyder.home.core.model.AssistantPanelReports
import dev.proflyder.home.core.model.AssistantPanelSkill
import dev.proflyder.home.core.model.AssistantPanelSkills
import dev.proflyder.home.core.model.AssistantPanelToolset
import dev.proflyder.home.core.model.AssistantPanelToolsets
import dev.proflyder.home.core.model.AssistantSignIn
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.VoiceRequest
import dev.proflyder.home.core.model.VoiceStatus
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.serialization.Serializable
import retrofit2.http.GET

@Serializable
internal data class AssistantPanelAgentDto(
    val id: String = "",
    val title: String = "",
    val project: String = "",
    val status: String = "",
    val runtimeSeconds: Long? = null,
)

@Serializable
internal data class AssistantPanelAgentsDto(val available: Boolean = false, val agents: List<AssistantPanelAgentDto> = emptyList())

@Serializable
internal data class AssistantPanelReportDto(
    val id: String = "",
    val channel: String = "",
    val requestedAt: Long = 0,
    val completedAt: Long? = null,
    val text: String = "",
    val failed: Boolean = false,
)

@Serializable
internal data class AssistantPanelReportsDto(val available: Boolean = false, val reports: List<AssistantPanelReportDto> = emptyList())

@Serializable
internal data class VoiceRequestDto(
    val id: String = "",
    val at: Long = 0,
    val text: String = "",
    val reply: String? = null,
    val latencyMs: Long? = null,
    val failed: Boolean = false,
)

@Serializable
internal data class McpServerAuthDto(
    val name: String = "",
    val status: String = "",
)

@Serializable
internal data class AssistantAuthDto(
    val cli: String = "",
    val mcp: List<McpServerAuthDto> = emptyList(),
)

@Serializable
internal data class VoiceStatusDto(
    val relayUp: Boolean = false,
    val assistantUp: Boolean = false,
    val assistantVersion: String = "",
    val auth: AssistantAuthDto? = null,
    val agentMode: Boolean = false,
    val requestsAvailable: Boolean = false,
    val requests: List<VoiceRequestDto> = emptyList(),
)

@Serializable
internal data class AssistantPanelSkillDto(
    val name: String = "",
    val description: String = "",
    val category: String? = null,
)

@Serializable
internal data class AssistantPanelSkillsDto(val available: Boolean = false, val skills: List<AssistantPanelSkillDto> = emptyList())

@Serializable
internal data class AssistantPanelToolsetDto(
    val name: String = "",
    val label: String = "",
    val description: String = "",
    val enabled: Boolean = false,
    val configured: Boolean = false,
    val tools: List<String> = emptyList(),
)

@Serializable
internal data class AssistantPanelToolsetsDto(val available: Boolean = false, val toolsets: List<AssistantPanelToolsetDto> = emptyList())

internal interface AssistantPanelApi {
    @Idempotent
    @GET("v1/assistant/agents")
    suspend fun agents(): Outcome<AssistantPanelAgentsDto>

    @Idempotent
    @GET("v1/assistant/reports")
    suspend fun reports(): Outcome<AssistantPanelReportsDto>

    @Idempotent
    @GET("v1/assistant/voice")
    suspend fun voice(): Outcome<VoiceStatusDto>

    @Idempotent
    @GET("v1/assistant/skills")
    suspend fun skills(): Outcome<AssistantPanelSkillsDto>

    @Idempotent
    @GET("v1/assistant/toolsets")
    suspend fun toolsets(): Outcome<AssistantPanelToolsetsDto>
}

internal fun agentStatus(raw: String): AssistantPanelAgentStatus = when (raw) {
    "active", "starting", "pending", "stopping" -> AssistantPanelAgentStatus.RUNNING
    "waiting" -> AssistantPanelAgentStatus.WAITING
    "idle" -> AssistantPanelAgentStatus.IDLE
    "error" -> AssistantPanelAgentStatus.FAILED
    else -> AssistantPanelAgentStatus.OTHER
}

internal fun AssistantPanelAgentsDto.toDomain(): AssistantPanelAgents = AssistantPanelAgents(
    available = available,
    agents = agents.map { AssistantPanelAgent(it.id, it.title, it.project, agentStatus(it.status), it.runtimeSeconds) },
)

internal fun AssistantPanelReportsDto.toDomain(): AssistantPanelReports = AssistantPanelReports(
    available = available,
    reports = reports.map { AssistantPanelReport(it.id, reportChannel(it.channel), it.requestedAt, it.completedAt, it.text, it.failed) },
)

internal fun reportChannel(raw: String): AssistantPanelReportChannel = when (raw) {
    "telegram" -> AssistantPanelReportChannel.TELEGRAM
    "app" -> AssistantPanelReportChannel.APP
    "voice" -> AssistantPanelReportChannel.VOICE
    else -> AssistantPanelReportChannel.UNKNOWN
}

internal fun VoiceStatusDto.toDomain(): VoiceStatus = VoiceStatus(
    relayUp = relayUp,
    assistantUp = assistantUp,
    assistantVersion = assistantVersion.takeUnless { it.equals(UNKNOWN_VERSION, ignoreCase = true) }.orEmpty(),
    agentMode = agentMode,
    requestsAvailable = requestsAvailable,
    requests = requests.map { VoiceRequest(it.id, it.at, it.text, it.reply, it.latencyMs, it.failed) },
    auth = auth?.toDomain(),
)

internal fun AssistantAuthDto.toDomain(): AssistantAuth = AssistantAuth(
    cli = cliSignIn(cli),
    mcp = mcp.map { AssistantMcpSignIn(it.name, mcpSignIn(it.status)) },
)

internal fun cliSignIn(raw: String): AssistantSignIn = when (raw) {
    CLI_SIGNED_IN -> AssistantSignIn.SIGNED_IN
    CLI_REQUIRED -> AssistantSignIn.REQUIRED
    else -> AssistantSignIn.UNKNOWN
}

internal fun mcpSignIn(raw: String): AssistantSignIn = when (raw) {
    MCP_CONNECTED -> AssistantSignIn.SIGNED_IN
    MCP_NEEDS_AUTH -> AssistantSignIn.REQUIRED
    MCP_FAILED -> AssistantSignIn.FAILED
    else -> AssistantSignIn.UNKNOWN
}

private const val CLI_SIGNED_IN = "ok"
private const val CLI_REQUIRED = "required"
private const val MCP_CONNECTED = "connected"
private const val MCP_NEEDS_AUTH = "needs_auth"
private const val MCP_FAILED = "failed"

internal fun AssistantPanelSkillsDto.toDomain(): AssistantPanelSkills = AssistantPanelSkills(
    available = available,
    skills = skills.map { AssistantPanelSkill(it.name, it.description, it.category?.takeIf(String::isNotBlank)) },
)

internal fun AssistantPanelToolsetsDto.toDomain(): AssistantPanelToolsets = AssistantPanelToolsets(
    available = available,
    toolsets = toolsets.map {
        AssistantPanelToolset(it.name, it.label.ifBlank { it.name }, it.description, it.enabled, it.configured, it.tools)
    },
)

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class HttpAssistantPanelClient(private val http: HomeHttp) : AssistantPanelClient {
    private val api: AssistantPanelApi by lazy { http.rest(AssistantPanelApi::class, Target.Control) }

    override suspend fun agents(): Outcome<AssistantPanelAgents> = api.agents().mapResult { it.toDomain() }

    override suspend fun reports(): Outcome<AssistantPanelReports> = api.reports().mapResult { it.toDomain() }

    override suspend fun voice(): Outcome<VoiceStatus> = api.voice().mapResult { it.toDomain() }

    override suspend fun skills(): Outcome<AssistantPanelSkills> = api.skills().mapResult { it.toDomain() }

    override suspend fun toolsets(): Outcome<AssistantPanelToolsets> = api.toolsets().mapResult { it.toDomain() }
}

private const val UNKNOWN_VERSION = "unknown"
