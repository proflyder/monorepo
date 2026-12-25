package dev.proflyder.home.feature.nodes.access

import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.Role
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodeFixtures.HOUR
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import dev.proflyder.home.feature.nodes.hub.Approval
import dev.proflyder.home.feature.nodes.hub.ApprovalSigner
import dev.proflyder.home.feature.nodes.identity.ApprovalKeyState
import dev.proflyder.home.feature.nodes.model.GrantOrder
import dev.proflyder.home.feature.nodes.model.NodeApp
import dev.proflyder.home.feature.nodes.model.NodeProblem
import java.net.ConnectException
import java.net.InetSocketAddress
import java.net.Socket
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NodeBoardTest {
    private val record = NodesHarness.localRecord()
    private val key = SessionKey(record.id, T3_APP_ID)
    private val harness = NodesHarness(record)
    private val board = harness.board
    private val gateway = harness.gateway
    private val noSigner = ApprovalSigner { error("not asked") }

    @After
    fun tearDown() = harness.close()

    @Test
    fun aReadingIsShownSavedAndOpensTheConnector() = runBlocking {
        gateway.reading = HubResult.Success(
            NodeFixtures.reading("desk", listOf(NodeApp(T3_APP_ID, true, HOUR), NodeApp("editor", true, HOUR)), listOf(NodeFixtures.grant())),
        )

        board.refresh(record.id)

        val node = node { it.live.reading != null && it.record.name == "desk" }
        assertEquals("desk", node.name)
        assertEquals(record.ports.keys + "editor", node.record.ports.keys)
        assertEquals(harness.clock.wallMillis, node.record.seenAtMillis)
        assertEquals(setOf(key), harness.sessions.state.value.keys)
    }

    @Test
    fun grantsOfOtherClientsOpenNothingHere() = runBlocking {
        gateway.reading = HubResult.Success(NodeFixtures.reading(grants = listOf(NodeFixtures.grant(client = NodeFixtures.ASSISTANT_ID))))
        board.refresh(record.id)

        assertTrue(harness.sessions.state.value.isEmpty())
    }

    @Test
    fun aFailedReadingKeepsTheLastOneAndTheOpenConnector() = runBlocking {
        open()
        gateway.reading = HubResult.Failed(HubFailure.UNREACHABLE)
        board.refresh(record.id)

        val node = node { it.live.problem != null }
        assertEquals(NodeProblem.Broken(HubFailure.UNREACHABLE), node.live.problem)
        assertEquals("studio", node.live.reading?.name)
        assertEquals(setOf(key), harness.sessions.state.value.keys)
    }

    @Test
    fun anInvalidatedKeyIsShownAlsoWhenTheMachineIsOffline() = runBlocking {
        harness.keys.state = ApprovalKeyState.INVALIDATED
        gateway.reading = HubResult.Failed(HubFailure.UNREACHABLE)
        board.refresh(record.id)

        assertEquals(ApprovalKeyState.INVALIDATED, node { it.live.problem != null }.live.approvalKey)
    }

    @Test
    fun anUnconfirmedClosingStaysClosedHereAndIsRepeated() = runBlocking {
        open()
        gateway.closing = HubResult.Failed(HubFailure.UNREACHABLE)

        assertFalse(board.closeOwnAccess(record.id, T3_APP_ID))
        assertTrue(harness.sessions.state.value.isEmpty())

        gateway.closing = HubResult.Success(Unit)
        gateway.reading = HubResult.Success(NodeFixtures.reading())
        board.refresh(record.id)
        board.refresh(record.id)

        assertEquals(2, gateway.calls.count { it == "close $T3_APP_ID" })
    }

    @Test
    fun aClosingTheMachineAlreadyDidCountsAsConfirmed() = runBlocking {
        listOf(DenyCode.DENY_CODE_NO_GRANT, DenyCode.DENY_CODE_LOCKED, DenyCode.DENY_CODE_NOT_ENROLLED).forEach { code ->
            gateway.closing = HubResult.Denied(code, 0)
            assertTrue(board.closeOwnAccess(record.id, T3_APP_ID))
        }
        gateway.closing = HubResult.Denied(DenyCode.DENY_CODE_RATE_LIMITED, 5)
        assertFalse(board.closeOwnAccess(record.id, T3_APP_ID))
    }

    @Test
    fun anAcceptedOpeningCancelsAWaitingClosing() = runBlocking {
        gateway.closing = HubResult.Failed(HubFailure.UNREACHABLE)
        board.closeOwnAccess(record.id, T3_APP_ID)
        gateway.reading = HubResult.Success(NodeFixtures.reading(grants = listOf(NodeFixtures.grant())))

        board.approve(record.id, order(GrantAction.GRANT_ACTION_OPEN), noSigner)

        assertEquals(setOf(key), harness.sessions.state.value.keys)
        assertEquals(1, gateway.calls.count { it == "close $T3_APP_ID" })
    }

    @Test
    fun aCancelledOpeningOpensNothing() = runBlocking {
        gateway.approving = { _, _, _ -> HubResult.Success(Approval.Cancelled) }
        board.approve(record.id, order(GrantAction.GRANT_ACTION_OPEN), noSigner)

        assertTrue(harness.sessions.state.value.isEmpty())
    }

    @Test
    fun closeAllClosesEveryOwnSession() = runBlocking {
        open()
        gateway.reading = HubResult.Success(NodeFixtures.reading())

        assertTrue(board.closeAllOwnAccess())
        assertTrue(harness.sessions.state.value.isEmpty())
        assertTrue("close $T3_APP_ID" in gateway.calls)
    }

    @Test
    fun stopAllNamesTheMachinesThatDidNotConfirm() = runBlocking {
        harness.store.put(NodeFixtures.record(2, "laptop"))
        open()
        gateway.locking = { if (it.name == "laptop") HubResult.Failed(HubFailure.UNREACHABLE) else HubResult.Success(Unit) }
        gateway.reading = HubResult.Success(NodeFixtures.reading(isLocked = true))

        assertEquals(listOf("laptop"), board.lockAll())
        assertTrue(harness.sessions.state.value.isEmpty())
    }

    @Test
    fun forgettingDeletesTheRecordAndBothKeys() = runBlocking {
        open()
        assertTrue(board.forget(record.id))

        assertEquals(record.aliases, harness.keys.deleted.toSet())
        assertTrue(harness.sessions.state.value.isEmpty())
        withTimeout(NodesHarness.LIMIT) { board.enrolled.first { !it } }
        assertTrue(board.forget(record.id))
    }

    @Test
    fun aFailedForgettingKeepsTheKeys() = runBlocking {
        harness.store.saves = false

        assertFalse(board.forget(record.id))
        assertTrue(harness.keys.deleted.isEmpty())
    }

    @Test
    fun removingThisPhoneOnTheMachineForgetsItHere() = runBlocking {
        board.approve(record.id, GrantOrder(GrantAction.GRANT_ACTION_REVOKE_CLIENT, record.clientId, Role.ROLE_OWNER), noSigner)

        assertTrue(harness.store.records.value.orEmpty().isEmpty())
    }

    @Test
    fun theRoleOfTheEnrolmentStaysAlsoWhenTheMachineNamesAnother() = runBlocking {
        gateway.reading = HubResult.Success(NodeFixtures.reading().copy(role = Role.ROLE_ASSISTANT))
        board.refresh(record.id)

        assertEquals(Role.ROLE_OWNER, harness.store.records.value.orEmpty().single().storedRole)
    }

    @Test
    fun aStartHoldsTheAddressOfEveryMachineAndForgettingFreesIt() = runBlocking {
        val address = checkNotNull(record.loopback(T3_APP_ID))
        board.start()
        awaitBound(address, isBound = true)

        assertTrue(harness.sessions.state.value.isEmpty())
        board.forget(record.id)
        awaitBound(address, isBound = false)
    }

    private suspend fun awaitBound(address: InetSocketAddress, isBound: Boolean) = withTimeout(NodesHarness.LIMIT) {
        while ((runCatching { Socket(address.address, address.port).close() }.exceptionOrNull() !is ConnectException) != isBound) delay(10)
    }

    @Test
    fun withoutMachinesThereIsNoNetworkWork() = runBlocking {
        val empty = NodesHarness()
        empty.board.start()
        empty.board.refreshAll()

        assertTrue(empty.gateway.calls.isEmpty())
        assertTrue(empty.hub.nodes.isEmpty())
        assertTrue(empty.hold.calls.isEmpty())
        empty.close()
    }

    private suspend fun open() {
        gateway.reading = HubResult.Success(NodeFixtures.reading(grants = listOf(NodeFixtures.grant())))
        board.refresh(record.id)
        assertTrue(key in harness.sessions.state.value)
    }

    private fun order(action: GrantAction) = GrantOrder(action, record.clientId, Role.ROLE_OWNER, T3_APP_ID, HOUR)

    private suspend fun node(isReached: (NodeSnapshot) -> Boolean): NodeSnapshot = withTimeout(NodesHarness.LIMIT) {
        board.nodes.first { nodes -> nodes.orEmpty().any { it.id == record.id && isReached(it) } }
    }.orEmpty().first { it.id == record.id }
}
