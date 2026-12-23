package dev.proflyder.home.feature.secrets.presentation

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.model.DeviceEnrollment
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.SecretEntry
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.presentation.viewModel
import dev.proflyder.home.core.ui.ViewModelSource
import dev.proflyder.home.feature.secrets.SecretsCatalogState
import dev.proflyder.home.feature.secrets.SecretsRepository
import dev.proflyder.home.feature.secrets.data.SecretsUnlockSession
import dev.proflyder.home.feature.secrets.di.SecretsFeatureScope
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach

internal data class SecretsCatalogGroup(val name: String, val entries: List<SecretEntry>)

internal data class SecretsCatalogUiState(
    val entries: List<SecretEntry> = emptyList(),
    val groups: List<SecretsCatalogGroup> = emptyList(),
    val query: String = "",
    val loading: Boolean = false,
    val truncated: Boolean = false,
    val failure: RemoteFailure? = null,
    val locked: Boolean = true,
    val device: DeviceEnrollment? = null,
) {
    val deviceNotEnrolled: Boolean get() = !locked && device?.enrolled == false

    val deviceEnrolled: Boolean get() = !locked && device?.enrolled == true
}

internal sealed interface SecretsCatalogIntent {
    data object Refresh : SecretsCatalogIntent
    data object RefreshDevice : SecretsCatalogIntent
    data class Query(val value: String) : SecretsCatalogIntent
    data class Open(val entry: SecretEntry) : SecretsCatalogIntent
    data object OpenDevice : SecretsCatalogIntent
}

internal sealed interface SecretsCatalogEvent {
    data class OpenPath(val path: String) : SecretsCatalogEvent
    data object OpenDevice : SecretsCatalogEvent
}

internal class SecretsCatalogViewModel(
    private val repository: SecretsRepository,
    val unlock: SecretsUnlockSession,
) : StateViewModel<SecretsCatalogUiState, SecretsCatalogIntent, SecretsCatalogEvent>(SecretsCatalogUiState()) {
    private var requested = false
    private var deviceJob: Job? = null

    init {
        combine(repository.catalog, unlock.unlocked) { catalog, unlocked ->
            Triple(catalog, unlocked, currentState.query)
        }
            .onEach { (catalog, unlocked, query) -> apply(catalog, query, unlocked) }
            .launchIn(viewModelScope)
    }

    override fun handle(intent: SecretsCatalogIntent) {
        when (intent) {
            SecretsCatalogIntent.Refresh -> refreshAll()
            SecretsCatalogIntent.RefreshDevice -> refreshDevice()
            is SecretsCatalogIntent.Query -> updateQuery(intent.value)
            is SecretsCatalogIntent.Open -> emit(SecretsCatalogEvent.OpenPath(intent.entry.path))
            SecretsCatalogIntent.OpenDevice -> emit(SecretsCatalogEvent.OpenDevice)
        }
    }

    private fun refreshAll() {
        if (currentState.locked) return
        repository.refresh()
        refreshDevice()
    }

    private fun refreshDevice() {
        if (currentState.locked) return
        deviceJob?.cancel()
        deviceJob = launch {
            when (val result = repository.device()) {
                is Outcome.Success -> updateState { copy(device = result.value) }
                is Outcome.Failure -> Unit
            }
        }
    }

    private fun updateQuery(value: String) {
        val query = value.trim()
        updateState { copy(query = query, groups = group(entries, query)) }
    }

    private fun apply(
        catalog: SecretsCatalogState,
        query: String,
        unlocked: Boolean,
    ) {
        updateState {
            copy(
                entries = catalog.entries,
                groups = group(catalog.entries, query),
                loading = catalog.loading,
                truncated = catalog.truncated,
                failure = catalog.failure,
                locked = !unlocked,
            )
        }
        if (unlocked) refreshOnce()
    }

    private fun refreshOnce() {
        if (requested) return
        requested = true
        repository.refresh()
        refreshDevice()
    }

    private fun group(entries: List<SecretEntry>, query: String): List<SecretsCatalogGroup> =
        entries.filter { it.matches(query) }
            .sortedBy(SecretEntry::path)
            .groupBy(SecretEntry::group)
            .map { (name, paths) -> SecretsCatalogGroup(name, paths) }
}

@ContributesIntoMap(AppScope::class, binding = binding<ViewModelSource>())
@ClassKey(SecretsCatalogViewModel::class)
@Inject
class SecretsCatalogViewModelSource internal constructor(
    private val scope: SecretsFeatureScope,
    private val unlock: SecretsUnlockSession,
) : ViewModelSource {
    override fun create(): ViewModel = scope.viewModel { SecretsCatalogViewModel(it.repository, unlock) }
}
