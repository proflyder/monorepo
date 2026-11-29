package dev.proflyder.home.feature.assistant

import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.model.AssistantInstance
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.network.AssistantSwitch
import dev.proflyder.home.core.network.AssistantPanelClient
import dev.proflyder.home.feature.assistant.data.HttpAssistantPanelRepository
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelEvent
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelIntent
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelSection
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class AssistantPanelViewModelTest {
    private class FakeRepository : AssistantPanelRepository {
        val mutable = MutableStateFlow(AssistantPanelState())
        override val state: StateFlow<AssistantPanelState> = mutable
        val refreshed = mutableListOf<AssistantPanelPart>()

        override fun refresh(panel: AssistantPanelPart) {
            refreshed += panel
        }
    }

    private class FakeClient(private val voice: Outcome<dev.proflyder.home.core.model.VoiceStatus>) : AssistantPanelClient {
        override suspend fun agents() = Outcome.Success(AssistantPanelFixtures.agents)
        override suspend fun reports() = Outcome.Success(AssistantPanelFixtures.reports)
        override suspend fun voice() = voice
        override suspend fun skills() = Outcome.Success(AssistantPanelFixtures.skills)
        override suspend fun toolsets() = Outcome.Success(AssistantPanelFixtures.toolsets)
    }

    private class FakeSwitch : AssistantSwitch {
        val mutable = MutableStateFlow(AssistantChoice())
        override val choice: StateFlow<AssistantChoice> = mutable
        var refreshes = 0
        val selected = mutableListOf<String>()

        override fun refresh() {
            refreshes += 1
        }

        override fun select(id: String) {
            selected += id
            mutable.value = mutable.value.copy(selectedId = id)
        }
    }

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun theScreenMirrorsTheRepositoryAndForwardsRefreshes() = runTest(UnconfinedTestDispatcher()) {
        val repository = FakeRepository()
        val viewModel = AssistantPanelViewModel(repository, FakeSwitch())
        viewModel.dispatch(AssistantPanelIntent.Refresh(AssistantPanelPart.VOICE))
        assertEquals(listOf(AssistantPanelPart.VOICE), repository.refreshed)

        repository.mutable.value = AssistantPanelFixtures.state
        assertEquals(AssistantPanelFixtures.voice, viewModel.state.value.panel.voice.value)
    }

    @Test
    fun aFailedRefreshWithDataIsReportedOnceAndAFirstFailureIsNot() = runTest(UnconfinedTestDispatcher()) {
        val repository = FakeRepository()
        val viewModel = AssistantPanelViewModel(repository, FakeSwitch())
        val events = mutableListOf<AssistantPanelEvent>()
        backgroundScope.launch { viewModel.events.toList(events) }
        val down = RemoteFailure.Offline("down")

        repository.mutable.value = AssistantPanelState(agents = Loaded(loading = true))
        repository.mutable.value = AssistantPanelState(agents = Loaded(failure = down))
        assertEquals(emptyList<AssistantPanelEvent>(), events)

        repository.mutable.value = AssistantPanelState(agents = Loaded(loading = true, value = AssistantPanelFixtures.agents))
        repository.mutable.value = AssistantPanelState(agents = Loaded(value = AssistantPanelFixtures.agents, failure = down))
        assertEquals(listOf(AssistantPanelEvent.RefreshFailed(down)), events)
    }

    @Test
    fun openingARowEmitsAScreenRoute() = runTest(UnconfinedTestDispatcher()) {
        val viewModel = AssistantPanelViewModel(FakeRepository(), FakeSwitch())
        val events = mutableListOf<AssistantPanelEvent>()
        backgroundScope.launch { viewModel.events.toList(events) }
        val destination = AssistantPanelSectionDestination(AssistantPanelSection.REPORTS)
        viewModel.dispatch(AssistantPanelIntent.Open(destination))
        assertEquals(listOf(AssistantPanelEvent.OpenRoute(Route.Screen(destination))), events)
    }

    @Test
    fun theRepositoryKeepsTheLastValueWhenARefreshFails() = runTest(UnconfinedTestDispatcher()) {
        val repository = HttpAssistantPanelRepository(FakeClient(Outcome.Success(AssistantPanelFixtures.voice)), backgroundScope, FakeSwitch())
        repository.refresh(AssistantPanelPart.VOICE)
        assertEquals(AssistantPanelFixtures.voice, repository.state.value.voice.value)
        assertFalse(repository.state.value.voice.loading)

        val failing = HttpAssistantPanelRepository(FakeClient(Outcome.Failure(RemoteFailure.Offline("down"))), backgroundScope, FakeSwitch())
        failing.refresh(AssistantPanelPart.VOICE)
        assertNull(failing.state.value.voice.value)
        assertEquals(RemoteFailure.Offline("down"), failing.state.value.voice.failure)
        failing.refresh(AssistantPanelPart.AGENTS)
        assertEquals(AssistantPanelFixtures.agents, failing.state.value.agents.value)
    }

    @Test
    fun theCatalogPanelsLoadIndependently() = runTest(UnconfinedTestDispatcher()) {
        val repository = HttpAssistantPanelRepository(FakeClient(Outcome.Success(AssistantPanelFixtures.voice)), backgroundScope, FakeSwitch())
        repository.refresh(AssistantPanelPart.TOOLSETS)
        assertEquals(AssistantPanelFixtures.toolsets, repository.state.value.toolsets.value)
        assertNull(repository.state.value.skills.value)
        repository.refresh(AssistantPanelPart.SKILLS)
        assertEquals(AssistantPanelFixtures.skills, repository.state.value.skills.value)
        assertFalse(repository.state.value.skills.loading)
    }

    @Test
    fun theScreenLoadsTheDirectoryAndForwardsTheChoice() = runTest(UnconfinedTestDispatcher()) {
        val switch = FakeSwitch()
        val viewModel = AssistantPanelViewModel(FakeRepository(), switch)
        assertEquals(1, switch.refreshes)
        val choice = AssistantChoice(listOf(AssistantInstance("personal", "Личный"), AssistantInstance("work", "Рабочий")), "personal")
        switch.mutable.value = choice
        assertEquals(choice, viewModel.state.value.assistants)
        viewModel.dispatch(AssistantPanelIntent.SelectAssistant("work"))
        assertEquals(listOf("work"), switch.selected)
    }

    @Test
    fun switchingTheAssistantDropsTheLoadedPanels() = runTest(UnconfinedTestDispatcher()) {
        val switch = FakeSwitch()
        switch.mutable.value = AssistantChoice(listOf(AssistantInstance("personal", "Личный")), "personal")
        val repository = HttpAssistantPanelRepository(FakeClient(Outcome.Success(AssistantPanelFixtures.voice)), backgroundScope, switch)
        repository.refresh(AssistantPanelPart.VOICE)
        assertEquals(AssistantPanelFixtures.voice, repository.state.value.voice.value)
        switch.select("work")
        assertNull(repository.state.value.voice.value)
    }
}
