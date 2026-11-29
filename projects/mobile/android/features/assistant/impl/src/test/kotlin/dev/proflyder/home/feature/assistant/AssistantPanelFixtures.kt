package dev.proflyder.home.feature.assistant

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
import dev.proflyder.home.core.model.VoiceRequest
import dev.proflyder.home.core.model.VoiceStatus

internal object AssistantPanelFixtures {
    const val NOON: Long = 1_763_640_000L

    val assistants = AssistantChoice(
        listOf(AssistantInstance("personal", "Личный"), AssistantInstance("work", "Рабочий")),
        selectedId = "personal",
    )

    val agents = AssistantPanelAgents(
        available = true,
        agents = listOf(
            AssistantPanelAgent("thr_1", "Почини свет в коридоре", "Station Lab", AssistantPanelAgentStatus.RUNNING, 754),
            AssistantPanelAgent("thr_4", "Разбор бэкапов", "Home Lab", AssistantPanelAgentStatus.WAITING, null),
            AssistantPanelAgent("thr_2", "Конспект по английскому", "English Notes", AssistantPanelAgentStatus.IDLE, null),
            AssistantPanelAgent("thr_3", "Обнови прошивку", "Station Lab", AssistantPanelAgentStatus.FAILED, null),
        ),
    )

    val reports = AssistantPanelReports(
        available = true,
        reports = listOf(
            AssistantPanelReport("41", AssistantPanelReportChannel.APP, NOON, NOON + 34, "Дом в порядке.\nK3s: 42 пода, проблем нет.\nКолонка: Pulsar 3.4, онлайн.", false),
            AssistantPanelReport("17", AssistantPanelReportChannel.TELEGRAM, NOON - 86_400, null, "", true),
        ),
    )

    val voice = VoiceStatus(
        relayUp = true,
        assistantUp = true,
        assistantVersion = "0.12.0",
        agentMode = false,
        requestsAvailable = true,
        requests = listOf(
            VoiceRequest("9", NOON + 120, "Поставь будильник на семь", "Будильник на 07:00 поставлен", 2350, false),
            VoiceRequest("7", NOON, "Какая завтра погода", null, null, true),
        ),
    )

    val toolsets = AssistantPanelToolsets(
        available = true,
        toolsets = listOf(
            AssistantPanelToolset("web", "Web search", "Search and fetch pages", enabled = true, configured = true, tools = listOf("web_extract", "web_search")),
            AssistantPanelToolset("image_gen", "Image generation", "Generate pictures", enabled = true, configured = false, tools = listOf("image_generate")),
            AssistantPanelToolset("browser", "Browser", "Headless browser", enabled = false, configured = false, tools = listOf("browser_click", "browser_open", "browser_type")),
        ),
    )

    val skills = AssistantPanelSkills(
        available = true,
        skills = listOf(
            AssistantPanelSkill("notes", "Plain notes without a category", null),
            AssistantPanelSkill("alarm-helper", "Explain alarm options", "home"),
            AssistantPanelSkill("report", "Full house report to Telegram", "home"),
            AssistantPanelSkill("arxiv", "Search arXiv papers", "research"),
        ),
    )

    val state = AssistantPanelState(
        agents = Loaded(value = agents),
        reports = Loaded(value = reports),
        voice = Loaded(value = voice),
        toolsets = Loaded(value = toolsets),
        skills = Loaded(value = skills),
    )
}
