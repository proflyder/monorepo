package dev.proflyder.home.feature.nodes.data

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import dev.proflyder.home.core.hub.ChannelIdentity
import dev.proflyder.home.core.testing.FakeAppLogger
import dev.proflyder.home.feature.nodes.FakeNodeKeys
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import dev.proflyder.home.feature.nodes.model.NodeRecord
import java.io.File
import java.io.IOException
import java.util.concurrent.atomic.AtomicInteger
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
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
    fun aMachineWhoseKeyIsUnreadableIsHiddenButStaysSavedAndReturns() = runBlocking {
        val studio = NodeFixtures.record()
        store.put(studio)
        store.put(NodeFixtures.record(2, "laptop"))
        keys.lostChannels += studio.channelAlias
        val restarted = newStore()
        awaitNames(restarted, setOf("laptop"))

        assertTrue(restarted.put(NodeFixtures.record(3, "desk")))
        assertTrue(restarted.change(NodeFixtures.nodeId(2)) { it.copy(name = "travel") })
        assertEquals(setOf("studio", "travel", "desk"), restarted.stored()?.records?.map { it.name }?.toSet())
        awaitNames(restarted, setOf("travel", "desk"))

        keys.lostChannels.clear()
        awaitNames(restarted, setOf("studio", "travel", "desk"))
    }

    @Test
    fun aKeyThatReturnsRightAfterItsCheckShowsTheMachine() = runBlocking {
        store.put(NodeFixtures.record())

        awaitNames(newStore(keys = ReturningKey(keys)), setOf("studio"))
    }

    @Test
    fun aFailedReadIsUnknownAndIsRepeated() = runBlocking {
        store.put(NodeFixtures.record())
        val failing = Failing(data)
        val restarted = newStore(failing)
        assertNull(restarted.stored())
        assertNull(restarted.records.value)

        failing.isBroken = false
        awaitNames(restarted, setOf("studio"))
        assertEquals("studio", restarted.stored()?.records?.single()?.name)
    }

    @Test
    fun theNextHostOutlivesTheMachine() = runBlocking {
        val studio = NodeFixtures.record().copy(hostNumber = 9)
        assertEquals(2, store.stored()?.nextHost)
        store.put(studio)
        store.remove(studio.id)

        assertEquals(10, newStore().stored()?.nextHost)
        assertEquals(emptyList<NodeRecord>(), newStore().stored()?.records)
    }

    @Test
    fun undecodableTextIsReportedAndNeverOverwritten() = runBlocking {
        val key = stringPreferencesKey("nodes_records")
        data.edit { it[key] = "{broken" }

        awaitNames(store, emptySet())
        assertTrue(logger.entries.isNotEmpty())
        assertNull(store.stored())
        assertFalse(store.put(NodeFixtures.record()))
        assertFalse(store.remove(NodeFixtures.nodeId()))
        assertEquals("{broken", data.data.first()[key])
    }

    private class ReturningKey(private val source: NodeKeys) : NodeKeys by source {
        private val checks = AtomicInteger()

        override fun channel(alias: String): ChannelIdentity? =
            source.channel(alias).takeIf { checks.getAndIncrement() > 0 }
    }

    private class Failing(private val source: DataStore<Preferences>) : DataStore<Preferences> by source {
        @Volatile
        var isBroken = true

        override val data: Flow<Preferences> = flow {
            if (isBroken) throw IOException("disk")
            emitAll(source.data)
        }
    }

    private fun newStore(data: DataStore<Preferences> = this.data, keys: NodeKeys = this.keys) =
        DataStoreNodeStore(data, keys, logger, scope, Dispatchers.IO)

    private suspend fun awaitNames(store: NodeStore, names: Set<String>) {
        val records = withTimeout(10.seconds) { store.records.first { it?.map(NodeRecord::name)?.toSet() == names } }
        assertEquals(names.size, records?.size)
    }
}
