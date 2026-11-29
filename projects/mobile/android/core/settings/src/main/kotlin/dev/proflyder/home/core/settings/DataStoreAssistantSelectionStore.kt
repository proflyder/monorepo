package dev.proflyder.home.core.settings

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import dev.proflyder.home.core.model.AssistantSelectionStore
import dev.proflyder.home.core.operation.suspendRunCatching
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import java.io.IOException
import kotlinx.coroutines.flow.first

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class DataStoreAssistantSelectionStore(
    private val dataStore: DataStore<Preferences>,
) : AssistantSelectionStore {
    override suspend fun load(): String? = suspendRunCatching { dataStore.data.first()[KEY_SELECTED] }
        .onFailure(::rethrowUnlessIo)
        .getOrNull()

    override suspend fun save(id: String) {
        suspendRunCatching { dataStore.edit { it[KEY_SELECTED] = id } }.onFailure(::rethrowUnlessIo)
    }

    private fun rethrowUnlessIo(failure: Throwable) {
        if (failure !is IOException) throw failure
    }

    private companion object {
        val KEY_SELECTED = stringPreferencesKey("assistant_selected_instance")
    }
}
