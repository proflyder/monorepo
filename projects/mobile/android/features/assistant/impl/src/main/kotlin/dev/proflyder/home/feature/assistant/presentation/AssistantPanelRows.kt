package dev.proflyder.home.feature.assistant.presentation

import android.content.Context
import android.text.format.DateFormat
import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.core.model.AssistantAuth
import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.model.AssistantInstance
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
import dev.proflyder.home.core.model.VoiceRequest
import dev.proflyder.home.core.model.VoiceStatus
import dev.proflyder.home.feature.assistant.AssistantPanelReportDestination
import dev.proflyder.home.feature.assistant.AssistantPanelSectionDestination
import dev.proflyder.home.feature.assistant.AssistantPanelState
import dev.proflyder.home.feature.assistant.AssistantPanelToolsetDestination
import dev.proflyder.home.feature.assistant.impl.R
import java.util.Date

internal class AssistantPanelRows(private val context: Context) {
    private val separator get() = context.getString(R.string.assistant_panel_separator)

    fun overview(choice: AssistantChoice = AssistantChoice()): List<AssistantPanelRow> = when (choice.switchable) {
        true -> assistants(choice) + header("sections", R.string.assistant_panel_sections_title) + sections()
        false -> sections()
    }

    private fun sections(): List<AssistantPanelRow> = AssistantPanelSection.entries.map { section ->
        AssistantPanelRow.Entry(
            key = "section:${section.route}",
            title = context.getString(section.titleRes),
            subtitle = context.getString(section.subtitleRes),
            target = AssistantPanelSectionDestination(section),
        )
    }

    private fun assistants(choice: AssistantChoice): List<AssistantPanelRow> =
        listOf(header("assistants", R.string.assistant_panel_assistants_title), assistantTabs(choice))

    private fun assistantTabs(choice: AssistantChoice): AssistantPanelRow.Assistants = AssistantPanelRow.Assistants(
        key = "assistants",
        ids = choice.instances.map(AssistantInstance::id),
        titles = choice.instances.map(AssistantInstance::title),
        selected = choice.instances.indexOfFirst(choice::isSelected),
    )

    private fun header(key: String, title: Int): AssistantPanelRow.Header = AssistantPanelRow.Header("header:$key", context.getString(title))

    fun section(section: AssistantPanelSection, state: AssistantPanelState): List<AssistantPanelRow> = when (section) {
        AssistantPanelSection.AGENTS -> state.agents.value?.let(::agents).orEmpty()
        AssistantPanelSection.REPORTS -> state.reports.value?.let(::reports).orEmpty()
        AssistantPanelSection.VOICE -> state.voice.value?.let(::voice).orEmpty()
        AssistantPanelSection.TOOLSETS -> state.toolsets.value?.let(::toolsets).orEmpty()
        AssistantPanelSection.SKILLS -> state.skills.value?.let(::skills).orEmpty()
    }

    fun toolset(toolset: AssistantPanelToolset?): List<AssistantPanelRow> {
        if (toolset == null) return listOf(note("toolset:none", R.string.assistant_panel_toolset_missing))
        val (status, tone) = toolsetState(toolset)
        return listOfNotNull(
            AssistantPanelRow.Entry("toolset:${toolset.name}", toolset.label, status, tone = tone),
            toolset.description.takeIf(String::isNotBlank)?.let { AssistantPanelRow.Note("toolset:description", it) },
            AssistantPanelRow.Header("toolset:tools", counted(R.string.assistant_panel_toolset_tools, toolset.tools.size)),
        ) + toolRows(toolset)
    }

    fun report(report: AssistantPanelReport?): List<AssistantPanelRow> = when (report) {
        null -> listOf(note("report:none", R.string.assistant_panel_report_missing))
        else -> listOf(
            AssistantPanelRow.Header("report:header", reportTime(report)),
            AssistantPanelRow.Body("report:body", report.text.ifEmpty { context.getString(R.string.assistant_panel_report_empty) }),
        )
    }

    private fun agents(agents: AssistantPanelAgents): List<AssistantPanelRow> = when {
        !agents.available -> listOf(note("agents:none", R.string.assistant_panel_agents_unavailable))
        agents.agents.isEmpty() -> listOf(note("agents:empty", R.string.assistant_panel_agents_empty))
        else -> agents.agents.map(::agentRow)
    }

    private fun agentRow(agent: AssistantPanelAgent): AssistantPanelRow.Entry = AssistantPanelRow.Entry(
        key = "agent:${agent.id}",
        title = agent.title.ifEmpty { agent.id },
        subtitle = join(agent.project, agent.runtimeSeconds?.let(::runtime)),
        value = context.getString(agentStatusLabel(agent.status)),
        tone = agentTone(agent.status),
    )

    private fun reports(reports: AssistantPanelReports): List<AssistantPanelRow> = when {
        !reports.available -> listOf(note("reports:none", R.string.assistant_panel_reports_unavailable))
        reports.reports.isEmpty() -> listOf(note("reports:empty", R.string.assistant_panel_reports_empty))
        else -> reports.reports.map(::reportRow)
    }

    private fun reportRow(report: AssistantPanelReport): AssistantPanelRow.Entry = AssistantPanelRow.Entry(
        key = "report:${report.id}",
        title = dateTime(report.requestedAtUnix),
        subtitle = join(channelLabel(report.channel), preview(report)),
        tone = if (report.failed) Tone.ERROR else Tone.NEUTRAL,
        target = AssistantPanelReportDestination(report.id),
    )

    private fun channelLabel(channel: AssistantPanelReportChannel): String? = when (channel) {
        AssistantPanelReportChannel.TELEGRAM -> context.getString(R.string.assistant_panel_channel_telegram)
        AssistantPanelReportChannel.APP -> context.getString(R.string.assistant_panel_channel_app)
        AssistantPanelReportChannel.VOICE -> context.getString(R.string.assistant_panel_channel_voice)
        AssistantPanelReportChannel.UNKNOWN -> null
    }

    private fun preview(report: AssistantPanelReport): String = when {
        report.failed -> context.getString(R.string.assistant_panel_report_failed)
        report.text.isEmpty() -> context.getString(R.string.assistant_panel_report_empty)
        else -> report.text.lineSequence().first { it.isNotBlank() }.trim()
    }

    private fun voice(voice: VoiceStatus): List<AssistantPanelRow> = buildList {
        add(AssistantPanelRow.Header("voice:health", context.getString(R.string.assistant_panel_voice_health)))
        add(stateRow("voice:proxy", R.string.assistant_panel_voice_proxy, voice.relayUp, null))
        add(stateRow("voice:assistant", R.string.assistant_panel_voice_assistant, voice.assistantUp, voice.assistantVersion.ifEmpty { null }))
        add(agentModeRow(voice.agentMode))
        voice.auth?.let { addAll(signIn(it)) }
        add(AssistantPanelRow.Header("voice:recent", context.getString(R.string.assistant_panel_voice_recent)))
        addAll(requests(voice))
    }

    private fun signIn(auth: AssistantAuth): List<AssistantPanelRow> =
        listOf(AssistantPanelRow.Header("auth:header", context.getString(R.string.assistant_panel_auth_title))) +
            signInRow("auth:cli", context.getString(R.string.assistant_panel_auth_cli), auth.cli) +
            auth.mcp.map { signInRow("auth:mcp:${it.name}", context.getString(R.string.assistant_panel_auth_mcp, it.name), it.state) }

    private fun signInRow(key: String, title: String, state: AssistantSignIn): AssistantPanelRow.Entry = AssistantPanelRow.Entry(
        key = key,
        title = title,
        subtitle = if (state == AssistantSignIn.REQUIRED) context.getString(R.string.assistant_panel_auth_hint) else "",
        value = context.getString(signInLabel(state)),
        valueTone = signInTone(state),
    )

    private fun signInLabel(state: AssistantSignIn): Int = when (state) {
        AssistantSignIn.SIGNED_IN -> R.string.assistant_panel_auth_signed_in
        AssistantSignIn.REQUIRED -> R.string.assistant_panel_auth_required
        AssistantSignIn.FAILED -> R.string.assistant_panel_auth_failed
        AssistantSignIn.UNKNOWN -> R.string.assistant_panel_auth_unknown
    }

    private fun signInTone(state: AssistantSignIn): Tone = when (state) {
        AssistantSignIn.REQUIRED -> Tone.ERROR
        AssistantSignIn.FAILED -> Tone.WARNING
        AssistantSignIn.SIGNED_IN, AssistantSignIn.UNKNOWN -> Tone.NEUTRAL
    }

    private fun stateRow(key: String, title: Int, up: Boolean, version: String?): AssistantPanelRow.Entry = AssistantPanelRow.Entry(
        key = key,
        title = context.getString(title),
        subtitle = version?.let { context.getString(R.string.assistant_panel_version, it) }.orEmpty(),
        value = context.getString(if (up) R.string.assistant_panel_state_up else R.string.assistant_panel_state_down),
        valueTone = if (up) Tone.NEUTRAL else Tone.ERROR,
    )

    private fun agentModeRow(active: Boolean): AssistantPanelRow.Entry = AssistantPanelRow.Entry(
        key = "voice:mode",
        title = context.getString(R.string.assistant_panel_voice_agent_mode),
        subtitle = context.getString(R.string.assistant_panel_voice_agent_mode_hint),
        value = context.getString(if (active) R.string.assistant_panel_mode_on else R.string.assistant_panel_mode_off),
    )

    private fun requests(voice: VoiceStatus): List<AssistantPanelRow> = when {
        !voice.requestsAvailable -> listOf(note("voice:none", R.string.assistant_panel_voice_unavailable))
        voice.requests.isEmpty() -> listOf(note("voice:empty", R.string.assistant_panel_voice_empty))
        else -> voice.requests.map(::requestRow)
    }

    private fun requestRow(request: VoiceRequest): AssistantPanelRow.Entry = AssistantPanelRow.Entry(
        key = "request:${request.id}",
        title = request.text,
        subtitle = join(
            request.reply ?: context.getString(R.string.assistant_panel_voice_no_reply),
            request.latencyMs?.let { context.getString(R.string.assistant_panel_latency, it / MILLIS_IN_SECOND) },
        ),
        value = time(request.atUnix),
        tone = if (request.failed) Tone.ERROR else Tone.NEUTRAL,
    )

    private fun toolsets(toolsets: AssistantPanelToolsets): List<AssistantPanelRow> = when {
        !toolsets.available -> listOf(note("toolsets:none", R.string.assistant_panel_toolsets_unavailable))
        toolsets.toolsets.isEmpty() -> listOf(note("toolsets:empty", R.string.assistant_panel_toolsets_empty))
        else -> toolsets.toolsets.map(::toolsetRow)
    }

    private fun toolsetRow(toolset: AssistantPanelToolset): AssistantPanelRow.Entry {
        val (status, tone) = toolsetState(toolset)
        return AssistantPanelRow.Entry(
            key = "toolset:${toolset.name}",
            title = toolset.label,
            subtitle = status,
            value = context.resources.getQuantityString(R.plurals.assistant_panel_tool_count, toolset.tools.size, toolset.tools.size),
            tone = tone,
            target = AssistantPanelToolsetDestination(toolset.name),
        )
    }

    private fun toolsetState(toolset: AssistantPanelToolset): Pair<String, Tone> = when {
        !toolset.enabled -> context.getString(R.string.assistant_panel_toolset_disabled) to Tone.NEUTRAL
        !toolset.configured -> context.getString(R.string.assistant_panel_toolset_unconfigured) to Tone.WARNING
        else -> context.getString(R.string.assistant_panel_toolset_enabled) to Tone.SUCCESS
    }

    private fun toolRows(toolset: AssistantPanelToolset): List<AssistantPanelRow> = when {
        toolset.tools.isEmpty() -> listOf(note("tools:empty", R.string.assistant_panel_tools_empty))
        else -> toolset.tools.map { AssistantPanelRow.Entry("tool:$it", it) }
    }

    private fun skills(skills: AssistantPanelSkills): List<AssistantPanelRow> = when {
        !skills.available -> listOf(note("skills:none", R.string.assistant_panel_skills_unavailable))
        skills.skills.isEmpty() -> listOf(note("skills:empty", R.string.assistant_panel_skills_empty))
        else -> skills.skills.groupBy(AssistantPanelSkill::category).flatMap { (category, group) -> skillGroup(category, group) }
    }

    private fun skillGroup(category: String?, skills: List<AssistantPanelSkill>): List<AssistantPanelRow> {
        val name = category ?: context.getString(R.string.assistant_panel_skills_uncategorized)
        val header = AssistantPanelRow.Header("skills:$name", context.getString(R.string.assistant_panel_counted, name, skills.size))
        return listOf(header) + skills.map { AssistantPanelRow.Entry("skill:${it.name}", it.name, it.description) }
    }

    private fun counted(title: Int, count: Int): String =
        context.getString(R.string.assistant_panel_counted, context.getString(title), count)

    private fun reportTime(report: AssistantPanelReport): String = join(
        context.getString(R.string.assistant_panel_report_requested, dateTime(report.requestedAtUnix)),
        report.completedAtUnix?.let { context.getString(R.string.assistant_panel_report_completed, time(it)) },
    )

    private fun agentStatusLabel(status: AssistantPanelAgentStatus): Int = when (status) {
        AssistantPanelAgentStatus.RUNNING -> R.string.assistant_panel_agent_running
        AssistantPanelAgentStatus.WAITING -> R.string.assistant_panel_agent_waiting
        AssistantPanelAgentStatus.IDLE -> R.string.assistant_panel_agent_idle
        AssistantPanelAgentStatus.FAILED -> R.string.assistant_panel_agent_failed
        AssistantPanelAgentStatus.OTHER -> R.string.assistant_panel_agent_other
    }

    private fun agentTone(status: AssistantPanelAgentStatus): Tone = when (status) {
        AssistantPanelAgentStatus.RUNNING -> Tone.SUCCESS
        AssistantPanelAgentStatus.WAITING -> Tone.WARNING
        AssistantPanelAgentStatus.FAILED -> Tone.ERROR
        AssistantPanelAgentStatus.IDLE, AssistantPanelAgentStatus.OTHER -> Tone.NEUTRAL
    }

    private fun runtime(seconds: Long): String = when {
        seconds >= SECONDS_IN_HOUR -> context.getString(
            R.string.assistant_panel_runtime_hours,
            seconds / SECONDS_IN_HOUR,
            seconds % SECONDS_IN_HOUR / SECONDS_IN_MINUTE,
        )
        else -> context.getString(R.string.assistant_panel_runtime_minutes, seconds / SECONDS_IN_MINUTE)
    }

    private fun note(key: String, text: Int): AssistantPanelRow.Note = AssistantPanelRow.Note(key, context.getString(text))

    private fun dateTime(unix: Long): String {
        val date = Date(unix * MILLIS)
        return DateFormat.getMediumDateFormat(context).format(date) + " " + DateFormat.getTimeFormat(context).format(date)
    }

    private fun time(unix: Long): String = DateFormat.getTimeFormat(context).format(Date(unix * MILLIS))

    private fun join(vararg parts: String?): String = parts.filterNot { it.isNullOrEmpty() }.joinToString(separator)

    private companion object {
        const val MILLIS = 1000L
        const val MILLIS_IN_SECOND = 1000.0
        const val SECONDS_IN_MINUTE = 60L
        const val SECONDS_IN_HOUR = 3600L
    }
}
