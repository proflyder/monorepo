package dev.proflyder.home.feature.control.presentation

import dev.proflyder.home.core.model.FavoriteRef
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.Scenario
import dev.proflyder.home.feature.control.ControlCatalogState
import dev.proflyder.home.feature.control.ControlFilter
import dev.proflyder.home.core.data.RefreshMode
import dev.proflyder.home.core.data.loadedItems
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.flow.runningFold

internal class ControlScreenSources(
    dependencies: ControlScreenDependencies,
    private val favorites: ControlFavorites,
    private val tiles: QuickTileLauncher,
    private val visible: Flow<Boolean>,
) {
    private val repository = dependencies.repository
    private val preferences = dependencies.preferences
    private val hubViews = HubViews(dependencies.clock)
    private val hub = dependencies.hub

    fun state(
        pending: Flow<Set<String>>,
        pendingScenarios: Flow<Set<String>>,
        layout: Flow<ControlLayout>,
    ): Flow<ControlUiState> = combine(remote(), pending, pendingScenarios, layout) { base, entries, scenarios, view ->
        base.copy(pending = entries, pendingScenarios = scenarios, layout = view)
    }

    fun loadFailures(): Flow<RemoteFailure> = repository.catalog
        .runningFold(ControlCatalogState() to ControlCatalogState()) { (_, previous), next -> previous to next }
        .mapNotNull { (previous, next) ->
            next.failure?.takeIf { previous.refreshing && !next.refreshing && next.entries.isNotEmpty() }
        }

    fun refresh() {
        repository.refresh()
        listOf(hub.timers, hub.reminders, hub.scenarios).forEach { it.refresh(RefreshMode.SOFT) }
    }

    private fun remote(): Flow<ControlUiState> {
        val scenarios = hub.scenarios.loadedItems()
        return combine(
            repository.catalog,
            hubViews.of(hub.timers.items, hub.reminders.items, visible),
            scenarios,
            favorites.resolved(repository.catalog, scenarios),
            preferences.filter.map { it ?: ControlFilter.All },
            ::assemble,
        )
    }

    private fun assemble(
        catalog: ControlCatalogState,
        hub: HubView,
        scenarios: List<Scenario>?,
        pinned: List<FavoriteRef>,
        filter: ControlFilter,
    ): ControlUiState = ControlUiState(
        catalog = catalog,
        hub = hub,
        scenarios = scenarios.orEmpty(),
        favorites = pinned,
        provided = tiles.tiles,
        filter = filter,
    )
}
