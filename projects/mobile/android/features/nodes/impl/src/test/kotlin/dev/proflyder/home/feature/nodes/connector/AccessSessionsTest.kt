package dev.proflyder.home.feature.nodes.connector

import agenthub.proto.channel.v1.DenyCode
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.hub.connector.RelayPath
import dev.proflyder.home.feature.nodes.FakeStockApps
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodeFixtures.HOUR
import dev.proflyder.home.feature.nodes.NodeFixtures.SECOND_NANOS
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.model.NodeProblem
import java.net.ConnectException
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AccessSessionsTest {
    private val record = NodesHarness.localRecord()
    private val key = SessionKey(record.id, T3_APP_ID)
    private val harness = NodesHarness(record)
    private val sessions = harness.sessions
    private val address = checkNotNull(record.loopback(T3_APP_ID))

    @After
    fun tearDown() = harness.close()

    @Test
    fun aGrantOpensTheAddressUntilItEnds() = runBlocking {
        listening()
        sessions.end(key)

        assertHeldWithoutAccess()
    }

    @Test
    fun theAddressOfAMachineIsHeldWithoutAccessAndOpensNoStream() = runBlocking {
        val dials = AtomicInteger()
        harness.hub.app = {
            dials.incrementAndGet()
            HubResult.Failed(HubFailure.INTERNAL)
        }
        sessions.keepAddresses(listOf(record))
        awaitHeld()

        repeat(3) { connect() }

        assertTrue(sessions.state.value.isEmpty())
        assertEquals(0, dials.get())
    }

    @Test
    fun aForgottenMachineFreesItsAddress() = runBlocking {
        listening()
        sessions.keepAddresses(emptyList())

        withTimeout(NodesHarness.LIMIT) { while (isHeld()) delay(10) }
        assertTrue(sessions.state.value.isEmpty())
    }

    @Test
    fun theEndOfAccessCutsAnOpenConnection() = runBlocking<Unit> {
        harness.hub.app = { awaitCancellation() }
        listening()
        val ended = async { connect() }
        delay(100)
        assertTrue(ended.isActive)

        sessions.end(key)

        withTimeout(NodesHarness.LIMIT) { ended.await() }
    }

    @Test
    fun withoutAnOpenGrantOrATrustedAppNothingListens() {
        sessions.follow(record, emptyList())
        sessions.follow(record, listOf(NodeFixtures.grant(seconds = 0)))
        sessions.follow(record, listOf(NodeFixtures.grant(app = "other")))
        listOf(StockAppState.MISSING, StockAppState.UNTRUSTED, StockAppState.UNKNOWN).forEach { state ->
            harness.apps.phoneApp = state
            sessions.follow(record, listOf(NodeFixtures.grant()))
        }

        assertTrue(sessions.state.value.isEmpty())
    }

    @Test
    fun aGrantThatDisappearsEndsAccessAndARenewalMovesTheDeadline() = runBlocking {
        listening()
        sessions.follow(record, listOf(NodeFixtures.grant(2 * HOUR)))
        assertEquals(2 * HOUR * SECOND_NANOS, sessions.state.value.getValue(key).deadlineNanos)

        sessions.follow(record, emptyList())
        assertHeldWithoutAccess()
    }

    @Test
    fun theDeadlineEndsTheSessionWithoutTheMachine() = runBlocking {
        sessions.follow(record, listOf(NodeFixtures.grant(seconds = 1)))
        harness.session(key) { it != null }
        harness.clock.elapsedNanos = 2 * SECOND_NANOS

        assertNull(harness.session(key) { it == null })
    }

    @Test
    fun aStrangerIsRefusedAndNoted() = runBlocking {
        harness.owner = FakeStockApps.APP_UID + 1
        listening()
        connect()

        assertNotNull(harness.session(key) { it?.hasStranger == true })
    }

    @Test
    fun aConnectionWithoutAKnownOwnerIsServedWhileAccessIsOpen() = runBlocking {
        harness.owner = UNKNOWN_UID
        harness.hub.app = { HubResult.Denied(DenyCode.DENY_CODE_APP_UNAVAILABLE, 0) }
        listening()
        connect()

        assertEquals(false, harness.session(key) { it?.problem != null }?.hasStranger)
    }

    @Test
    fun aChangeOfTheVpnKeepsTheGrantAndTheListener() = runBlocking<Unit> {
        harness.hub.app = { awaitCancellation() }
        listening()
        val address = sessions.state.value.getValue(key).address
        listOf(RelayPath.TUNNEL, RelayPath.DIRECT).forEach { harness.routes.paths.value = it }

        val held = async { connect() }
        delay(100)
        assertTrue(held.isActive)
        assertEquals(address, sessions.state.value.getValue(key).address)
        assertTrue(sessions.state.value.getValue(key).isListening)
        sessions.end(key)
        withTimeout(NodesHarness.LIMIT) { held.await() }
    }

    @Test
    fun aReadingAfterAnOutageClearsItsMessage() = runBlocking {
        harness.hub.app = { HubResult.Failed(HubFailure.HANDSHAKE) }
        listening()
        connect()
        harness.session(key) { it?.problem != null }

        sessions.follow(record, listOf(NodeFixtures.grant()))

        assertNull(sessions.state.value.getValue(key).problem)
    }

    @Test
    fun aRefusalThatEndsAccessIsFollowedByAReading() = runBlocking {
        val gone = listOf(
            DenyCode.DENY_CODE_NO_GRANT,
            DenyCode.DENY_CODE_LOCKED,
            DenyCode.DENY_CODE_NOT_ENROLLED,
            DenyCode.DENY_CODE_APP_UNKNOWN,
            DenyCode.DENY_CODE_ROLE_FORBIDDEN,
        )
        gone.forEach { assertEndsAccess(it) }
    }

    private suspend fun assertEndsAccess(code: DenyCode) {
        harness.hub.app = { HubResult.Denied(code, 0) }
        listening()
        connect()
        assertNull(harness.session(key) { it == null })
        assertEquals(record.id, withTimeout(NodesHarness.LIMIT) { sessions.refusals.first() })
    }

    @Test
    fun anotherFailureKeepsTheListenerAndIsShown() = runBlocking {
        harness.hub.app = { HubResult.Denied(DenyCode.DENY_CODE_APP_UNAVAILABLE, 0) }
        listening()
        connect()
        val refused = harness.session(key) { it?.problem != null }
        assertEquals(NodeProblem.Refused(DenyCode.DENY_CODE_APP_UNAVAILABLE), refused?.problem)

        harness.hub.app = { HubResult.Failed(HubFailure.NODE_KEY_MISMATCH) }
        connect()
        val broken = harness.session(key) { it?.problem is NodeProblem.Broken }
        assertEquals(NodeProblem.Broken(HubFailure.NODE_KEY_MISMATCH), broken?.problem)
    }

    @Test
    fun aTakenAddressIsAnErrorAndARestartTriesTheSameAddress() = runBlocking {
        val squatter = ServerSocket(address.port, 1, address.address)
        sessions.follow(record, listOf(NodeFixtures.grant()))
        val taken = harness.session(key) { it?.link == SessionLink.ADDRESS_TAKEN }
        squatter.close()

        sessions.restart(record, T3_APP_ID)

        val restarted = harness.session(key) { it?.link == SessionLink.LISTENING }
        assertEquals(taken?.address, restarted?.address)
    }

    @Test
    fun aRestartAndAQuickReopeningKeepTheAddress() = runBlocking {
        listening()
        repeat(20) { restartAndReopen() }
    }

    private suspend fun restartAndReopen() {
        sessions.restart(record, T3_APP_ID)
        assertEquals(SessionLink.LISTENING, settled())
        sessions.end(key)
        listening()
    }

    @Test
    fun endingAMachineClosesOnlyItsSessions() = runBlocking {
        listening()
        sessions.endNode(NodeFixtures.nodeId(2))
        assertEquals(setOf(key), sessions.state.value.keys)

        sessions.endNode(record.id)
        assertTrue(sessions.state.value.isEmpty())
        assertEquals(FakeStockApps.APP_UID, harness.owner)
    }

    private suspend fun listening() {
        sessions.follow(record, listOf(NodeFixtures.grant()))
        assertEquals(SessionLink.LISTENING, settled())
    }

    private suspend fun settled(): SessionLink? = harness.session(key) { it != null && it.link != SessionLink.STARTING }?.link

    private suspend fun connect() = withContext(Dispatchers.IO) {
        runCatching { Socket(address.address, address.port).use { client -> client.getInputStream().read() } }
    }

    private suspend fun awaitHeld() = withTimeout(NodesHarness.LIMIT) { while (!isHeld()) delay(10) }

    private fun isHeld(): Boolean = runCatching { Socket(address.address, address.port).close() }.exceptionOrNull() !is ConnectException

    private suspend fun assertHeldWithoutAccess() {
        assertTrue(isHeld())
        withTimeout(NodesHarness.LIMIT) { connect() }
        assertNull(sessions.state.value[key])
    }
}
