package dev.proflyder.home.feature.scenarios

import dev.proflyder.home.core.navigation.RouteArgs
import androidx.lifecycle.SavedStateHandle
import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.model.ControlAction
import dev.proflyder.home.core.model.ControlCatalog
import dev.proflyder.home.core.model.ControlEntry
import dev.proflyder.home.core.model.ControlKind
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.Scenario
import dev.proflyder.home.core.model.ScenarioDraft
import dev.proflyder.home.core.network.ControlCatalogClient
import dev.proflyder.home.core.testing.TestFixtures
import dev.proflyder.home.feature.scenarios.domain.LoadScenario
import dev.proflyder.home.feature.scenarios.domain.SaveScenario
import dev.proflyder.home.core.designsystem.LightParamsEdit
import dev.proflyder.home.core.designsystem.apply
import dev.proflyder.home.core.model.LightControls
import dev.proflyder.home.core.model.LightParams
import dev.proflyder.home.core.model.LightRanges
import dev.proflyder.home.core.model.LocalJson
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.ScenarioStep
import dev.proflyder.home.core.model.VolumeControls
import dev.proflyder.home.feature.scenarios.data.ScenarioRemote
import dev.proflyder.home.feature.scenarios.data.CatalogStepParams
import dev.proflyder.home.feature.scenarios.presentation.editor.DelayForm
import dev.proflyder.home.feature.scenarios.presentation.editor.DraftSection
import dev.proflyder.home.feature.scenarios.presentation.editor.EditorForm
import dev.proflyder.home.feature.scenarios.presentation.editor.LightForm
import dev.proflyder.home.feature.scenarios.presentation.editor.scenarioDraftSession
import dev.proflyder.home.feature.scenarios.presentation.editor.ScenarioEditorIntent
import dev.proflyder.home.feature.scenarios.presentation.editor.ScenarioEditorViewModel
import dev.proflyder.home.feature.scenarios.presentation.editor.ScenarioPrompt
import dev.proflyder.home.feature.scenarios.presentation.editor.VolumeForm
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ScenarioEditorViewModelTest {
    @After
    fun resetMainDispatcher() = Dispatchers.resetMain()

    private val entry = ControlEntry(
        id = "light.kitchen",
        kind = ControlKind.LIGHT,
        title = "Kitchen light",
        room = "Kitchen",
        icon = "",
        actions = setOf(ControlAction.SET, ControlAction.TURN_OFF),
        power = null,
        available = true,
        light = LightControls(brightness = true, colorTemp = false, color = false),
    )

    @Test
    fun catalogLoadedBeforeScenarioIsNotErasedByScenarioState() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val viewModel = viewModel(catalogDelayMillis = 0, scenarioDelayMillis = 100)
        advanceUntilIdle()

        val state = viewModel.state.value
        assertEquals(1, state.catalog.entries.size)
        assertFalse(state.catalog.loading)
        assertNull(state.catalog.error)
        assertEquals("sc-1", state.draft.existingId)
    }

    @Test
    fun catalogLoadedAfterScenarioStillUpdatesTheSameState() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val viewModel = viewModel(catalogDelayMillis = 100, scenarioDelayMillis = 0)
        advanceUntilIdle()

        val state = viewModel.state.value
        assertEquals(1, state.catalog.entries.size)
        assertFalse(state.catalog.loading)
        assertEquals("sc-1", state.draft.existingId)
    }

    @Test
    fun catalogErrorSurvivesScenarioLoad() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val viewModel = viewModel(
            catalogDelayMillis = 0,
            scenarioDelayMillis = 100,
            catalogFailure = RemoteFailure.Offline("no catalog"),
        )
        advanceUntilIdle()

        val state = viewModel.state.value
        assertEquals(0, state.catalog.entries.size)
        assertFalse(state.catalog.loading)
        assertEquals("sc-1", state.draft.existingId)
        assertEquals(RemoteFailure.Offline("no catalog"), state.catalog.error)
    }

    @Test
    fun openFormLivesInStateAndCommitsIntoTheDraft() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val viewModel = viewModel(catalogDelayMillis = 0, scenarioDelayMillis = 0)
        advanceUntilIdle()

        viewModel.dispatch(ScenarioEditorIntent.AddDelayStep)
        val opened = viewModel.state.value.editor as DelayForm
        viewModel.dispatch(ScenarioEditorIntent.UpdateForm(opened.copy(amount = "5")))
        viewModel.dispatch(ScenarioEditorIntent.CommitForm)

        val state = viewModel.state.value
        assertNull(state.editor)
        assertEquals(listOf(ScenarioStep.Delay(300)), state.draft.steps)
    }

    @Test
    fun lightStepIsEditedAsTypedParams() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val viewModel = viewModel(catalogDelayMillis = 0, scenarioDelayMillis = 0)
        advanceUntilIdle()

        viewModel.dispatch(ScenarioEditorIntent.AddCatalogStep)
        viewModel.dispatch(ScenarioEditorIntent.EntryPicked(entry.id))
        assertTrue(viewModel.state.value.prompt is ScenarioPrompt.ChooseAction)
        viewModel.dispatch(ScenarioEditorIntent.ActionChosen("set"))
        val form = viewModel.state.value.editor as LightForm
        assertEquals(LightRanges.MIN_BRIGHTNESS, form.editor.params.brightnessPct)
        val edited = form.copy(editor = form.editor.apply(LightParamsEdit.Brightness(40)).apply(LightParamsEdit.Transition("2")))
        viewModel.dispatch(ScenarioEditorIntent.UpdateForm(edited))
        viewModel.dispatch(ScenarioEditorIntent.CommitForm)

        val step = viewModel.state.value.draft.steps.single() as ScenarioStep.Catalog
        assertEquals("set", step.action)
        assertEquals(LightParams(brightnessPct = 40, transitionSeconds = 2.0), CatalogStepParams.lightParams(step.paramsJson))
    }

    @Test
    fun editingAColourStepKeepsTheColourAndUnknownParams() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val saved = TestFixtures.read("colour_params.json")
        val lamp = entry.copy(light = LightControls(brightness = true, colorTemp = true, color = true, minKelvin = 2000, maxKelvin = 6500, kelvin = 3000))
        val viewModel = editing(lamp, "set", saved)
        advanceUntilIdle()

        val form = viewModel.openStep(lamp, "set") as LightForm
        assertNull(form.editor.params.kelvin)
        viewModel.dispatch(ScenarioEditorIntent.UpdateForm(form.copy(editor = form.editor.apply(LightParamsEdit.Brightness(40)))))
        viewModel.dispatch(ScenarioEditorIntent.CommitForm)

        val expected = TestFixtures.read("colour_params_edited.json")
        assertEquals(LocalJson.parseToJsonElement(expected), LocalJson.parseToJsonElement(viewModel.savedParams()))
    }

    @Test
    fun aVolumeStepAsksForTheLevel() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val viewModel = editing(speaker, "set", TestFixtures.read("volume_params.json"))
        advanceUntilIdle()

        val form = viewModel.openStep(speaker, "set") as VolumeForm
        assertEquals(40, form.level)
        viewModel.dispatch(ScenarioEditorIntent.UpdateForm(form.copy(level = 55)))
        viewModel.dispatch(ScenarioEditorIntent.CommitForm)
        assertEquals(TestFixtures.read("volume_params_edited.json"), viewModel.savedParams())
    }

    @Test
    fun anotherActionOfTheSameEntryStartsWithoutTheOldParams() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val viewModel = editing(speaker, "set", TestFixtures.read("volume_params.json"))
        advanceUntilIdle()

        assertNull(viewModel.openStep(speaker, "mute"))
        assertEquals("{}", viewModel.savedParams())
    }

    @Test
    fun anActionWhoseParamsCannotBeAskedIsNotOffered() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val plain = entry.copy(kind = ControlKind.SWITCH, light = null, actions = setOf(ControlAction.SET, ControlAction.TURN_ON, ControlAction.TURN_OFF))
        val viewModel = viewModel(catalogDelayMillis = 0, scenarioDelayMillis = 0, entry = plain)
        advanceUntilIdle()

        viewModel.dispatch(ScenarioEditorIntent.AddCatalogStep)
        viewModel.dispatch(ScenarioEditorIntent.EntryPicked(plain.id))
        assertEquals(listOf("turn_off", "turn_on"), (viewModel.state.value.prompt as ScenarioPrompt.ChooseAction).actions)
    }

    @Test
    fun reloadAfterAConflictAsksTheServer() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val remote = FakeScenarioRemote(0)
        val viewModel = viewModel(catalogDelayMillis = 0, scenarioDelayMillis = 0, remote = remote)
        advanceUntilIdle()
        remote.current = scenario().copy(label = "Changed elsewhere", revision = 4)

        viewModel.dispatch(ScenarioEditorIntent.Reload)
        advanceUntilIdle()

        assertEquals(4L, viewModel.state.value.existing?.revision)
        assertEquals("Changed elsewhere", viewModel.state.value.draft.label)
    }

    private val speaker = entry.copy(
        id = "volume.station",
        kind = ControlKind.VOLUME,
        actions = setOf(ControlAction.SET, ControlAction.MUTE),
        light = null,
        volume = VolumeControls(level = 25),
    )

    private fun editing(target: ControlEntry, action: String, paramsJson: String): ScenarioEditorViewModel {
        val remote = FakeScenarioRemote(0)
        remote.current = scenario().copy(steps = listOf(ScenarioStep.Catalog(target.id, action, paramsJson)))
        return viewModel(catalogDelayMillis = 0, scenarioDelayMillis = 0, remote = remote, entry = target)
    }

    private fun ScenarioEditorViewModel.openStep(target: ControlEntry, action: String): EditorForm? {
        dispatch(ScenarioEditorIntent.Edit(DraftSection.STEPS, 0))
        dispatch(ScenarioEditorIntent.EntryPicked(target.id))
        dispatch(ScenarioEditorIntent.ActionChosen(action))
        return state.value.editor
    }

    private fun ScenarioEditorViewModel.savedParams(): String =
        (state.value.draft.steps.single() as ScenarioStep.Catalog).paramsJson

    @Test
    fun draftSurvivesRecreationFromSavedState() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val handle = SavedStateHandle()
        val first = viewModel(catalogDelayMillis = 0, scenarioDelayMillis = 0, handle = handle, scenarioId = null)
        advanceUntilIdle()
        first.dispatch(ScenarioEditorIntent.SetLabel("Night"))

        val second = viewModel(catalogDelayMillis = 0, scenarioDelayMillis = 0, handle = handle, scenarioId = null)
        advanceUntilIdle()
        assertEquals("Night", second.state.value.draft.label)
    }

    @Test
    fun aTimedOutCreateIsRetriedWithTheSameKeyAfterRestore() = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        val saved = SavedStateHandle()
        val remote = FakeScenarioRemote(0).apply { createFailure = RemoteFailure.Timeout }
        val first = viewModel(catalogDelayMillis = 0, scenarioDelayMillis = 0, handle = saved, scenarioId = null, remote = remote)
        first.dispatch(ScenarioEditorIntent.SetLabel("Night"))
        first.dispatch(ScenarioEditorIntent.Save)
        advanceUntilIdle()
        remote.createFailure = null
        val copy = SavedStateHandle(saved.keys().associateWith { saved.get<Any?>(it) })
        viewModel(catalogDelayMillis = 0, scenarioDelayMillis = 0, handle = copy, scenarioId = null, remote = remote)
            .dispatch(ScenarioEditorIntent.Save)
        advanceUntilIdle()
        assertEquals(2, remote.createKeys.size)
        assertEquals(1, remote.createKeys.toSet().size)
    }

    private fun viewModel(
        catalogDelayMillis: Long,
        scenarioDelayMillis: Long,
        catalogFailure: RemoteFailure? = null,
        handle: SavedStateHandle = SavedStateHandle(),
        scenarioId: String? = "sc-1",
        remote: ScenarioRemote = FakeScenarioRemote(scenarioDelayMillis),
        entry: ControlEntry = this.entry,
    ): ScenarioEditorViewModel {
        scenarioId?.let { handle[RouteArgs.KEY] = RouteArgs(ScenarioEditorDestination(it).route) }
        val repository = remote.store(Dispatchers.Main)
        return ScenarioEditorViewModel(
            repository = repository,
            loadScenario = LoadScenario(repository),
            saveScenario = SaveScenario(repository),
            catalogClient = FakeCatalogClient(catalogDelayMillis, catalogFailure, entry),
            session = scenarioDraftSession(handle, FakeSettings()),
            scenarioId = scenarioId,
        )
    }

    private class FakeScenarioRemote(private val delayMillis: Long) : ScenarioRemote {
        var current = scenario()
        var createFailure: RemoteFailure? = null
        val createKeys = mutableListOf<String>()

        override suspend fun list(): Outcome<List<Scenario>> = Outcome.Success(listOf(current))
        override suspend fun get(id: String): Outcome<Scenario> {
            if (delayMillis > 0) delay(delayMillis)
            return Outcome.Success(current)
        }
        override suspend fun create(draft: ScenarioDraft, idempotencyKey: String): Outcome<Scenario> {
            createKeys += idempotencyKey
            return createFailure?.let { Outcome.Failure(it) } ?: Outcome.Success(scenario())
        }
        override suspend fun update(existing: Scenario, draft: ScenarioDraft): Outcome<Scenario> =
            Outcome.Success(scenario())
        override suspend fun setEnabled(id: String, enabled: Boolean): Outcome<Scenario> =
            Outcome.Success(scenario())
        override suspend fun delete(id: String): Outcome<Boolean> = Outcome.Success(true)
        override suspend fun run(id: String, idempotencyKey: String): Outcome<String> =
            Outcome.Success("evt-1")
    }

    private class FakeCatalogClient(
        private val delayMillis: Long,
        private val failure: RemoteFailure?,
        private val entry: ControlEntry,
    ) : ControlCatalogClient {
        override suspend fun fetch(): Outcome<ControlCatalog> {
            if (delayMillis > 0) delay(delayMillis)
            failure?.let { return Outcome.Failure(it) }
            return Outcome.Success(ControlCatalog(listOf(entry), statesOk = true))
        }
    }

    private class FakeSettings : ConnectionSettingsStore {
        override val config: StateFlow<ConnectionConfig> = MutableStateFlow(ConnectionConfig())
        override val tokenStatus: StateFlow<TokenStatus> = MutableStateFlow(TokenStatus.ABSENT)
        override suspend fun updateToken(bearerToken: String?): Outcome<Unit> = Outcome.Success(Unit)
    }

    private companion object {
        fun scenario() = Scenario(
            id = "sc-1",
            label = "Evening",
            description = "",
            enabled = true,
            revision = 3,
            createdUnix = 0,
            updatedUnix = 0,
            triggers = emptyList(),
            conditions = emptyList(),
            steps = emptyList(),
            continueOnError = false,
            nextDueUnix = 0,
        )
    }
}
