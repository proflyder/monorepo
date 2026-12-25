package dev.proflyder.home.feature.nodes.data

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.MutablePreferences
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import dev.proflyder.home.core.model.AppLogger
import dev.proflyder.home.core.model.warn
import dev.proflyder.home.core.operation.suspendRunCatching
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import dev.proflyder.home.feature.nodes.model.LoopbackPlan
import dev.proflyder.home.feature.nodes.model.NodeRecord
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.FlowCollector
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.retryWhen
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.transformLatest
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json

@OptIn(ExperimentalCoroutinesApi::class)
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
        .retryWhen { _, attempt -> waitForStorage(attempt) }
        .map { it[KEY_RECORDS] }
        .distinctUntilChanged()
        .transformLatest { emitUsable(decode(it).orEmpty()) }
        .flowOn(io)
        .stateIn(scope, SharingStarted.Eagerly, null)

    override suspend fun stored(): StoredNodes? = suspendRunCatching { dataStore.data.first() }
        .onFailure { logger.warn(TAG, "The machines were not read") }
        .getOrNull()
        ?.let(::storedIn)

    override suspend fun put(record: NodeRecord): Boolean =
        save { records -> records.filterNot { it.id == record.id } + record }

    override suspend fun change(nodeId: String, change: (NodeRecord) -> NodeRecord): Boolean =
        save { records -> records.map { if (it.id == nodeId) change(it) else it } }

    override suspend fun remove(nodeId: String): Boolean =
        save { records -> records.filterNot { it.id == nodeId } }

    private suspend fun waitForStorage(attempt: Long): Boolean {
        logger.warn(TAG, "The machines were not read")
        delay(RETRIES[minOf(attempt, RETRIES.lastIndex.toLong()).toInt()])
        return true
    }

    private suspend fun FlowCollector<List<NodeRecord>>.emitUsable(all: List<NodeRecord>) {
        var isComplete = emitUsableOnce(all)
        for (pause in RETRIES) {
            if (isComplete) break
            delay(pause)
            isComplete = emitUsableOnce(all)
        }
    }

    private suspend fun FlowCollector<List<NodeRecord>>.emitUsableOnce(all: List<NodeRecord>): Boolean {
        val usable = all.filter(::isUsable)
        emit(usable)
        return usable.size == all.size
    }

    private fun isUsable(record: NodeRecord): Boolean = record.hubNode() != null && keys.channel(record.channelAlias) != null

    private fun storedIn(preferences: Preferences): StoredNodes? =
        decode(preferences[KEY_RECORDS])?.let { StoredNodes(it, LoopbackPlan.nextHost(preferences[KEY_NEXT_HOST], it)) }

    private fun decode(text: String?): List<NodeRecord>? {
        if (text == null) return emptyList()
        return runCatching { json.decodeFromString(FORMAT, text) }
            .onFailure { logger.warn(TAG, "The saved machines cannot be decoded") }
            .getOrNull()
    }

    private suspend fun save(change: (List<NodeRecord>) -> List<NodeRecord>): Boolean =
        suspendRunCatching { dataStore.edit { write(it, change) } }
            .onFailure { logger.warn(TAG, "The machines were not saved") }
            .isSuccess

    private fun write(preferences: MutablePreferences, change: (List<NodeRecord>) -> List<NodeRecord>) {
        val stored = checkNotNull(storedIn(preferences)) { "The saved machines cannot be decoded" }
        val records = change(stored.records)
        preferences[KEY_RECORDS] = json.encodeToString(FORMAT, records)
        preferences[KEY_NEXT_HOST] = LoopbackPlan.nextHost(stored.nextHost, records)
    }

    private companion object {
        const val TAG = "NodeStore"
        val KEY_RECORDS = stringPreferencesKey("nodes_records")
        val KEY_NEXT_HOST = intPreferencesKey("nodes_next_host")
        val RETRIES = listOf(1.seconds, 5.seconds, 30.seconds, 2.minutes)
        val FORMAT = ListSerializer(NodeRecord.serializer())
        val json = Json { ignoreUnknownKeys = true }
    }
}
