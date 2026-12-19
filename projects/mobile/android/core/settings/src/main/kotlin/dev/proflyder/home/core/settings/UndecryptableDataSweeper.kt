package dev.proflyder.home.core.settings

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import dev.proflyder.home.core.operation.suspendRunCatching
import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@ContributesIntoSet(AppScope::class, binding = binding<AppStartable>())
@Inject
class UndecryptableDataSweeper(
    private val dataStore: DataStore<Preferences>,
    private val groups: Set<SealedPreferences>,
    private val scope: CoroutineScope,
    @IoDispatcher private val io: CoroutineDispatcher,
) : AppStartable {
    override fun start() {
        scope.launch { sweep() }
    }

    suspend fun sweep(): Set<String> = withContext(io) { sweepStored() }

    private suspend fun sweepStored(): Set<String> {
        val stored = suspendRunCatching { dataStore.data.first() }.getOrNull() ?: return emptySet()
        val stale = groups.flatMap { group -> group.entries.filter { group.isStale(stored, it) } }
        if (stale.isNotEmpty()) dataStore.edit { preferences -> stale.forEach { preferences.drop(it) } }
        return stale.map { it.key.name }.toSet()
    }

    private fun SealedPreferences.isStale(stored: Preferences, entry: SealedEntry): Boolean =
        stored[entry.key]?.let(cipher::isUndecryptable) ?: false

    private fun androidx.datastore.preferences.core.MutablePreferences.drop(entry: SealedEntry) {
        remove(entry.key)
        entry.companions.forEach { remove(it) }
    }
}
