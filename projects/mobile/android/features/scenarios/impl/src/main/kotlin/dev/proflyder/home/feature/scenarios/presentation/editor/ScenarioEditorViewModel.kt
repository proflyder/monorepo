package dev.proflyder.home.feature.scenarios.presentation.editor

import dev.proflyder.home.core.navigation.Route
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.model.ControlCatalog
import dev.proflyder.home.core.model.Field
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.Scenario
import dev.proflyder.home.core.model.ScenarioDraft
import dev.proflyder.home.core.navigation.destination
import dev.proflyder.home.core.network.ControlCatalogClient
import dev.proflyder.home.core.presentation.EditorDraftSession
import dev.proflyder.home.core.presentation.RouteNotice
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.ui.SavedStateViewModelFactory
import dev.proflyder.home.feature.scenarios.ScenarioEditorDestination
import dev.proflyder.home.feature.scenarios.ScenarioRepository
import dev.proflyder.home.feature.scenarios.ScenarioValidation
import dev.proflyder.home.feature.scenarios.domain.LoadScenario
import dev.proflyder.home.feature.scenarios.domain.SaveScenario
import dev.proflyder.home.feature.scenarios.impl.R
import dev.proflyder.home.feature.scenarios.isScenarioConflict
import dev.proflyder.home.core.presentation.viewModel
import dev.proflyder.home.feature.scenarios.di.ScenariosFeatureScope
import dev.proflyder.home.feature.scenarios.di.ScenariosGraph
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding

internal class ScenarioEditorViewModel(
    private val repository: ScenarioRepository,
    private val loadScenario: LoadScenario,
    private val saveScenario: SaveScenario,
    private val catalogClient: ControlCatalogClient,
    private val session: ScenarioDraftSession,
    scenarioId: String?,
) : StateViewModel<ScenarioEditorUiState, ScenarioEditorIntent, ScenarioEditorEvent>(ScenarioEditorUiState()),
    EditorStateHost {
    private val prompts = ScenarioPromptFlow(this)
    private val loads by latest()

    override val current: ScenarioEditorUiState get() = currentState

    init {
        refreshCatalog()
        val restored = session.restored
        session.pendingCompletion?.let { announce(it) }
        when {
            restored != null -> restore(restored)
            scenarioId != null -> load { loadScenario(scenarioId) }
            else -> session.persist(currentState.draft)
        }
    }

    override fun update(reducer: ScenarioEditorUiState.() -> ScenarioEditorUiState) = updateState(reducer)

    override fun notify(event: ScenarioEditorEvent) = emit(event)

    override fun editDraft(transform: (ScenarioEditorDraft) -> ScenarioEditorDraft) {
        updateState { copy(draft = transform(draft), error = null, prompt = prompt.takeUnless { it == ScenarioPrompt.Conflict }) }
        session.edited(currentState.draft)
    }

    override fun handle(intent: ScenarioEditorIntent) {
        when (intent) {
            is ScenarioEditorIntent.SetLabel -> editDraft { it.copy(label = intent.value) }
            is ScenarioEditorIntent.SetDescription -> editDraft { it.copy(description = intent.value) }
            is ScenarioEditorIntent.SetEnabled -> editDraft { it.copy(enabled = intent.value) }
            is ScenarioEditorIntent.SetContinueOnError -> editDraft { it.copy(continueOnError = intent.value) }
            is ScenarioEditorIntent.Remove -> editDraft { it.removed(intent.section, intent.index) }
            is ScenarioEditorIntent.MoveStep -> editDraft { it.copy(steps = it.steps.moved(intent.index, intent.delta)) }
            else -> handlePrompt(intent)
        }
    }

    private fun handlePrompt(intent: ScenarioEditorIntent) {
        when (intent) {
            ScenarioEditorIntent.AddTimeTrigger -> prompts.addTimeTrigger()
            ScenarioEditorIntent.AddTimeWindow -> prompts.addTimeWindow()
            ScenarioEditorIntent.AddEntityCondition -> pickEntry(EntryPurpose.NewCondition)
            ScenarioEditorIntent.AddCatalogStep -> pickEntry(EntryPurpose.Step(EditTarget.New))
            ScenarioEditorIntent.AddSpeakStep -> prompts.open(SpeakForm(EditTarget.New, ""))
            ScenarioEditorIntent.AddDelayStep -> prompts.open(DelayForm.of(EditTarget.New, DelayForm.DEFAULT_SECONDS))
            ScenarioEditorIntent.PickConditionEntity -> pickEntry(EntryPurpose.ConditionEntity)
            is ScenarioEditorIntent.Edit -> prompts.edit(intent.section, intent.index)
            is ScenarioEditorIntent.EntryPicked -> prompts.entryPicked(intent.entryId)
            is ScenarioEditorIntent.ShowSettingsEntries -> prompts.showSettingsEntries(intent.visible)
            is ScenarioEditorIntent.ActionChosen -> prompts.actionChosen(intent.action)
            is ScenarioEditorIntent.UpdateForm -> prompts.updateForm(intent.form)
            ScenarioEditorIntent.CommitForm -> prompts.commitForm()
            ScenarioEditorIntent.CancelForm -> updateState { copy(editor = null) }
            ScenarioEditorIntent.DismissPrompt -> prompts.prompt(null)
            else -> handleCommand(intent)
        }
    }

    private fun handleCommand(intent: ScenarioEditorIntent) {
        when (intent) {
            ScenarioEditorIntent.ReloadCatalog -> refreshCatalog()
            ScenarioEditorIntent.Save -> save()
            ScenarioEditorIntent.RequestDelete -> prompts.prompt(ScenarioPrompt.ConfirmDelete)
            ScenarioEditorIntent.ConfirmDelete -> delete()
            ScenarioEditorIntent.Reload -> reload()
            ScenarioEditorIntent.CompletionShown -> {
                session.consumeCompletion()
                emit(ScenarioEditorEvent.OpenRoute(Route.Back))
            }
            else -> Unit
        }
    }

    private fun pickEntry(purpose: EntryPurpose) {
        if (currentState.catalog.error != null) refreshCatalog()
        prompts.prompt(ScenarioPrompt.PickEntry(purpose))
        closeEmptyPicker()
    }

    private fun closeEmptyPicker() {
        val state = currentState
        if (state.prompt !is ScenarioPrompt.PickEntry || !state.catalog.loaded || state.catalog.entries.isNotEmpty()) return
        updateState { copy(prompt = null) }
        emit(ScenarioEditorEvent.Error(R.string.scenarios_catalog_empty))
    }

    private fun restore(draft: ScenarioEditorDraft) {
        updateState { copy(existing = draft.restoredExisting(), draft = draft) }
        if (draft.existingId == null) session.adoptRestoredCreate(draft.toScenarioDraft())
    }

    private fun refreshCatalog() {
        if (currentState.catalog.loading) return
        updateState { copy(catalog = catalog.copy(loading = true, error = null)) }
        launch {
            val result = catalogClient.fetch()
            updateState { copy(catalog = catalog.loadedFrom(result)) }
            closeEmptyPicker()
        }
    }

    private fun load(request: suspend () -> Outcome<Scenario>) {
        updateState { copy(loading = true, error = null, prompt = null) }
        loads.launch { onLoaded(request()) }
    }

    private fun reload() {
        val id = currentState.existing?.id ?: currentState.draft.existingId ?: return
        load { repository.load(id) }
    }

    private fun onLoaded(result: Outcome<Scenario>) {
        when (result) {
            is Outcome.Success -> adopt(result.value)
            is Outcome.Failure -> updateState { copy(loading = false, error = result.failure, loadFailed = existing == null) }
        }
    }

    private fun adopt(scenario: Scenario) {
        updateState {
            copy(loading = false, saving = false, existing = scenario, draft = ScenarioEditorDraftCodec.fromScenario(scenario), error = null, loadFailed = false)
        }
        session.persist(currentState.draft)
    }

    private fun save() {
        val state = currentState
        if (state.saving) return
        val payload = state.draft.toScenarioDraft()
        val problem = if (state.hasUnsupportedParts) RemoteFailure.Validation(Field.UNSUPPORTED) else ScenarioValidation.validate(payload)
        if (problem != null) return updateState { copy(error = problem) }
        updateState { copy(saving = true, error = null, prompt = null) }
        launch { onSaved(submit(state.existing ?: state.draft.restoredExisting(), payload)) }
    }

    private suspend fun submit(existing: Scenario?, payload: ScenarioDraft): Outcome<Scenario> =
        session.submit(payload.takeIf { existing == null }) { key -> saveScenario(existing, payload, key) }

    private fun onSaved(result: Outcome<Scenario>) {
        when (result) {
            is Outcome.Success -> saved(result.value, created = currentState.existing == null)
            is Outcome.Failure -> updateState {
                copy(saving = false, error = result.failure, prompt = ScenarioPrompt.Conflict.takeIf { result.failure.isScenarioConflict() })
            }
        }
    }

    private fun delete() {
        val existing = currentState.existing ?: return
        if (currentState.saving) return
        updateState { copy(saving = true, error = null, prompt = null) }
        launch {
            when (val result = repository.delete(existing.id)) {
                is Outcome.Success -> finish(ScenarioEditorCompletion.DELETED).also { updateState { copy(saving = false) } }
                is Outcome.Failure -> updateState { copy(saving = false, error = result.failure) }
            }
        }
    }

    private fun saved(scenario: Scenario, created: Boolean) {
        adopt(scenario)
        finish(ScenarioEditorCompletion.SAVED, scenario.id.takeIf { created })
    }

    private fun finish(completion: ScenarioEditorCompletion, created: String? = null) {
        session.complete(completion)
        announce(completion, created)
    }

    private fun announce(completion: ScenarioEditorCompletion, created: String? = null) {
        val open = created?.let { Route.Screen(ScenarioEditorDestination(it)) }
        val text = if (completion == ScenarioEditorCompletion.SAVED) R.string.scenarios_saved else R.string.scenarios_deleted
        emit(ScenarioEditorEvent.Finished(RouteNotice(text, open)))
    }
}

internal fun scenarioDraftSession(savedState: SavedStateHandle, settings: ConnectionSettingsStore): ScenarioDraftSession =
    EditorDraftSession(savedState, "scenario", ScenarioEditorDraftCodec, ScenarioEditorCompletion.entries) {
        settings.config.value.endpoint?.baseUrl().orEmpty()
    }

internal fun CatalogState.loadedFrom(result: Outcome<ControlCatalog>): CatalogState = when (result) {
    is Outcome.Success -> CatalogState(entries = result.value.entries)
    is Outcome.Failure -> copy(loading = false, error = result.failure)
}

@ContributesIntoMap(AppScope::class, binding = binding<SavedStateViewModelFactory>())
@ClassKey(ScenarioEditorViewModel::class)
@Inject
class ScenarioEditorViewModelSource internal constructor(
    private val scope: ScenariosFeatureScope,
    private val catalogClient: ControlCatalogClient,
    private val settings: ConnectionSettingsStore,
) : SavedStateViewModelFactory {
    override fun create(savedState: SavedStateHandle): ViewModel = scope.viewModel { graph -> build(graph, savedState) }

    private fun build(graph: ScenariosGraph, savedState: SavedStateHandle) = ScenarioEditorViewModel(
        repository = graph.repository,
        loadScenario = graph.loadScenario,
        saveScenario = graph.saveScenario,
        catalogClient = catalogClient,
        session = scenarioDraftSession(savedState, settings),
        scenarioId = savedState.destination(ScenarioEditorDestination)?.scenarioId,
    )
}
