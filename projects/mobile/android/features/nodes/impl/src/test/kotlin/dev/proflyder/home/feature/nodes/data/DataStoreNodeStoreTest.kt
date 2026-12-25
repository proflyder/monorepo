package dev.proflyder.home.feature.nodes.data

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import dev.proflyder.home.core.testing.FakeAppLogger
import dev.proflyder.home.feature.nodes.FakeNodeKeys
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.model.NodeRecord
import java.io.File
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class DataStoreNodeStoreTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val data: DataStore<Preferences> by lazy {
        PreferenceDataStoreFactory.create(scope = scope) { File(folder.root, "nodes.preferences_pb") }
    }
    private val keys = FakeNodeKeys()
    private val logger = FakeAppLogger()
    private val store by lazy { newStore() }

    @After
    fun tearDown() = scope.cancel()

    @Test
    fun machinesAreSavedChangedAndRemoved() = runBlocking {
        val first = NodeFixtures.record()
        val second = NodeFixtures.record(2, "laptop")
        assertTrue(store.put(first))
        assertTrue(store.put(second))
        assertTrue(store.put(first.copy(name = "desk")))
        awaitNames(newStore(), setOf("desk", "laptop"))

        assertTrue(store.change(second.id) { it.copy(name = "travel") })
        awaitNames(store, setOf("desk", "travel"))
        assertTrue(store.remove(first.id))
        awaitNames(store, setOf("travel"))
    }

    @Test
    fun aMachineWhoseChannelKeyIsGoneIsNotShown() = runBlocking {
        store.put(NodeFixtures.record())
        store.put(NodeFixtures.record(2, "laptop"))
        keys.lostChannels += NodeFixtures.record().channelAlias

        awaitNames(newStore(), setOf("laptop"))
    }

    @Test
    fun unreadableTextIsAnEmptyListAndIsReported() = runBlocking {
        data.edit { it[stringPreferencesKey("nodes_records")] = "{broken" }

        awaitNames(store, emptySet())
        assertTrue(logger.entries.isNotEmpty())
        assertTrue(store.put(NodeFixtures.record()))
        awaitNames(store, setOf("studio"))
    }

    private fun newStore() = DataStoreNodeStore(data, keys, logger, scope, Dispatchers.IO)

    private suspend fun awaitNames(store: NodeStore, names: Set<String>) {
        val records = withTimeout(10.seconds) { store.records.first { it?.map(NodeRecord::name)?.toSet() == names } }
        assertEquals(names.size, records?.size)
    }
}
