package dev.proflyder.home.feature.nodes.data

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.stringPreferencesKey
import dev.proflyder.home.core.model.AppLogger
import dev.proflyder.home.core.model.warn
import dev.proflyder.home.core.operation.suspendRunCatching
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import dev.proflyder.home.feature.nodes.model.NodeRecord
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json

@SingleIn(AppScope::class)
@Inject
internal class DataStoreNodeStore(
    private val dataStore: DataStore<Preferences>,
    private val keys: NodeKeys,
    private val logger: AppLogger,
    scope: CoroutineScope,
    @IoDispatcher io: CoroutineDispatcher,
) : NodeStore {
    override val records: StateFlow<List<NodeRecord>?> = dataStore.data
        .catch { emit(emptyPreferences()) }
        .map { it[KEY_RECORDS] }
        .distinctUntilChanged()
        .map(::usable)
        .flowOn(io)
        .stateIn(scope, SharingStarted.Eagerly, null)

    override suspend fun put(record: NodeRecord): Boolean =
        save { records -> records.filterNot { it.id == record.id } + record }

    override suspend fun change(nodeId: String, change: (NodeRecord) -> NodeRecord): Boolean =
        save { records -> records.map { if (it.id == nodeId) change(it) else it } }

    override suspend fun remove(nodeId: String): Boolean =
        save { records -> records.filterNot { it.id == nodeId } }

    private fun usable(text: String?): List<NodeRecord> =
        decode(text).filter { it.hubNode() != null && keys.channel(it.channelAlias) != null }

    private fun decode(text: String?): List<NodeRecord> {
        if (text == null) return emptyList()
        return runCatching { json.decodeFromString(FORMAT, text) }
            .onFailure { logger.warn(TAG, "The saved machines cannot be read") }
            .getOrDefault(emptyList())
    }

    private suspend fun save(change: (List<NodeRecord>) -> List<NodeRecord>): Boolean = suspendRunCatching {
        dataStore.edit { it[KEY_RECORDS] = json.encodeToString(FORMAT, change(usable(it[KEY_RECORDS]))) }
    }.onFailure { logger.warn(TAG, "The machines were not saved") }.isSuccess

    private companion object {
        const val TAG = "NodeStore"
        val KEY_RECORDS = stringPreferencesKey("nodes_records")
        val FORMAT = ListSerializer(NodeRecord.serializer())
        val json = Json { ignoreUnknownKeys = true }
    }
}
