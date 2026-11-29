package dev.proflyder.home.feature.assistant

import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.core.model.AssistantAuth
import dev.proflyder.home.core.model.AssistantMcpSignIn
import dev.proflyder.home.core.model.AssistantPanelAgents
import dev.proflyder.home.core.model.AssistantSignIn
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelRow
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelRows
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelSection
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.model.AssistantInstance

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "en")
class AssistantPanelRowsTest {
    private val rows = AssistantPanelRows(RuntimeEnvironment.getApplication())

    @Test
    fun theOverviewLinksEverySection() {
        val overview = rows.overview().map { it as AssistantPanelRow.Entry }
        assertEquals(listOf("Agents", "Reports", "Voice", "Toolsets", "Skills"), overview.map { it.title })
        assertEquals(
            AssistantPanelSection.entries.map(::AssistantPanelSectionDestination),
            overview.map { it.target },
        )
    }

    @Test
    fun theOverviewOffersTheAssistantsOnlyWhenThereIsAChoice() {
        val single = AssistantChoice(listOf(AssistantInstance("personal", "Личный")), "personal")
        assertEquals(rows.overview(), rows.overview(single))
        val overview = rows.overview(AssistantPanelFixtures.assistants)
        assertEquals(AssistantPanelRow.Header("header:assistants", "Assistant"), overview[0])
        assertEquals(
            AssistantPanelRow.Assistants("assistants", listOf("personal", "work"), listOf("Личный", "Рабочий"), selected = 0),
            overview[1],
        )
        assertEquals(AssistantPanelRow.Header("header:sections", "Sections"), overview[2])
        assertEquals(AssistantPanelSection.entries.size, overview.drop(3).size)
    }

    @Test
    fun agentsShowStatusAndRuntimeWithoutTargets() {
        val agents = rows.section(AssistantPanelSection.AGENTS, AssistantPanelFixtures.state).map { it as AssistantPanelRow.Entry }
        assertEquals("Station Lab · 12 min", agents[0].subtitle)
        assertEquals("Running", agents[0].value)
        assertEquals(Tone.SUCCESS, agents[0].tone)
        assertEquals("Waiting for you", agents[1].value)
        assertEquals(Tone.WARNING, agents[1].tone)
        assertEquals("Done", agents[2].value)
        assertEquals(Tone.ERROR, agents[3].tone)
        assertTrue(agents.all { it.target == null })
    }

    @Test
    fun anUnavailableBridgeIsANote() {
        val state = AssistantPanelFixtures.state.copy(agents = Loaded(value = AssistantPanelAgents(available = false, agents = emptyList())))
        val note = rows.section(AssistantPanelSection.AGENTS, state).single() as AssistantPanelRow.Note
        assertEquals("The agent server is unavailable.", note.text)
    }

    @Test
    fun reportsPreviewTheFirstLineAndOpenTheReport() {
        val reports = rows.section(AssistantPanelSection.REPORTS, AssistantPanelFixtures.state).map { it as AssistantPanelRow.Entry }
        assertEquals("App chat · Дом в порядке.", reports[0].subtitle)
        assertEquals(AssistantPanelReportDestination("41"), reports[0].target)
        assertEquals("Telegram · The assistant failed to finish the report", reports[1].subtitle)
        assertEquals(Tone.ERROR, reports[1].tone)
        val detail = rows.report(AssistantPanelFixtures.reports.reports.first())
        assertEquals(AssistantPanelFixtures.reports.reports.first().text, (detail.last() as AssistantPanelRow.Body).text)
        assertTrue(rows.report(null).single() is AssistantPanelRow.Note)
    }

    @Test
    fun voiceShowsHealthThenRequestsWithLatency() {
        val voice = rows.section(AssistantPanelSection.VOICE, AssistantPanelFixtures.state)
        assertEquals(listOf("Health", "Recent requests"), voice.filterIsInstance<AssistantPanelRow.Header>().map { it.title })
        val entries = voice.filterIsInstance<AssistantPanelRow.Entry>()
        assertEquals("Version 0.12.0", entries[1].subtitle)
        assertEquals(Tone.NEUTRAL, entries[1].tone)
        assertEquals(Tone.NEUTRAL, entries[1].valueTone)
        val request = entries.first { it.key == "request:9" }
        assertEquals("Будильник на 07:00 поставлен · 2.4 s", request.subtitle)
        val failed = entries.first { it.key == "request:7" }
        assertEquals("No reply", failed.subtitle)
        assertEquals(Tone.ERROR, failed.tone)
        assertNull(failed.target)
        val mode = entries.first { it.key == "voice:mode" }
        assertEquals("Station voice to a bb thread", mode.title)
        assertEquals("When on, speaker phrases go to the bb thread created by voice instead of the assistant", mode.subtitle)
        assertEquals("Off", mode.value)
    }

    @Test
    fun voiceShowsCliAndMcpSignInWithAHintWhenRequired() {
        val auth = AssistantAuth(
            cli = AssistantSignIn.REQUIRED,
            mcp = listOf(AssistantMcpSignIn("home", AssistantSignIn.SIGNED_IN), AssistantMcpSignIn("music", AssistantSignIn.FAILED)),
        )
        val state = AssistantPanelFixtures.state.copy(voice = Loaded(value = AssistantPanelFixtures.voice.copy(auth = auth)))
        val voice = rows.section(AssistantPanelSection.VOICE, state)
        assertEquals(listOf("Health", "Sign-in", "Recent requests"), voice.filterIsInstance<AssistantPanelRow.Header>().map { it.title })
        val entries = voice.filterIsInstance<AssistantPanelRow.Entry>().filter { it.key.startsWith("auth:") }
        assertEquals(listOf("CLI", "MCP server home", "MCP server music"), entries.map { it.title })
        assertEquals(listOf("Sign-in required", "Signed in", "Unavailable"), entries.map { it.value })
        assertEquals(listOf(Tone.ERROR, Tone.NEUTRAL, Tone.WARNING), entries.map { it.valueTone })
        assertEquals("Send /login to the bot or run mise run assistant:cli on the workstation", entries[0].subtitle)
        assertEquals("", entries[1].subtitle)
    }

    @Test
    fun aMissingVersionHidesTheSubtitleAndADownServiceIsRed() {
        val state = AssistantPanelFixtures.state.copy(voice = Loaded(value = AssistantPanelFixtures.voice.copy(assistantUp = false, assistantVersion = "")))
        val assistant = rows.section(AssistantPanelSection.VOICE, state).filterIsInstance<AssistantPanelRow.Entry>()[1]
        assertEquals("", assistant.subtitle)
        assertEquals(Tone.ERROR, assistant.valueTone)
    }

    @Test
    fun toolsetsShowStateAndToolCountAndOpenTheirTools() {
        val toolsets = rows.section(AssistantPanelSection.TOOLSETS, AssistantPanelFixtures.state).map { it as AssistantPanelRow.Entry }
        assertEquals(listOf("Web search", "Image generation", "Browser"), toolsets.map { it.title })
        assertEquals("Enabled", toolsets[0].subtitle)
        assertEquals("2 tools", toolsets[0].value)
        assertEquals(Tone.SUCCESS, toolsets[0].tone)
        assertEquals(Tone.WARNING, toolsets[1].tone)
        assertEquals("Disabled", toolsets[2].subtitle)
        assertEquals(AssistantPanelToolsetDestination("web"), toolsets[0].target)
    }

    @Test
    fun aToolsetListsItsToolsAndAMissingOneIsExplained() {
        val detail = rows.toolset(AssistantPanelFixtures.toolsets.named("browser"))
        assertEquals(
            listOf("toolset:browser", "toolset:description", "toolset:tools", "tool:browser_click", "tool:browser_open", "tool:browser_type"),
            detail.map { it.key },
        )
        assertEquals("Tools · 3", (detail[2] as AssistantPanelRow.Header).title)
        assertEquals(listOf("toolset:none"), rows.toolset(null).map { it.key })
    }

    @Test
    fun skillsAreGroupedByCategory() {
        val skills = rows.section(AssistantPanelSection.SKILLS, AssistantPanelFixtures.state)
        assertEquals(
            listOf(
                "skills:No category", "skill:notes",
                "skills:home", "skill:alarm-helper", "skill:report",
                "skills:research", "skill:arxiv",
            ),
            skills.map { it.key },
        )
        assertEquals("home · 2", (skills[2] as AssistantPanelRow.Header).title)
    }

    @Test
    fun anUnavailableCatalogIsANote() {
        val state = AssistantPanelState(
            toolsets = Loaded(value = AssistantPanelFixtures.toolsets.copy(available = false)),
            skills = Loaded(value = AssistantPanelFixtures.skills.copy(available = false, skills = emptyList())),
        )
        assertEquals(listOf("toolsets:none"), rows.section(AssistantPanelSection.TOOLSETS, state).map { it.key })
        assertEquals(listOf("skills:none"), rows.section(AssistantPanelSection.SKILLS, state).map { it.key })
    }
}
