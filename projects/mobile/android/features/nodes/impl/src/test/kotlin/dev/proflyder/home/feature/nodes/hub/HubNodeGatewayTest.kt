package dev.proflyder.home.feature.nodes.hub

import agenthub.proto.channel.v1.AppState
import agenthub.proto.channel.v1.AppStatus
import agenthub.proto.channel.v1.ApprovalAccepted
import agenthub.proto.channel.v1.Challenge
import agenthub.proto.channel.v1.ClientFrame
import agenthub.proto.channel.v1.ClientList
import agenthub.proto.channel.v1.ClockFault
import agenthub.proto.channel.v1.CloseGrantResult
import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.EnrolledClient
import agenthub.proto.channel.v1.Grant
import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.GrantList
import agenthub.proto.channel.v1.GrantStatement
import agenthub.proto.channel.v1.GuardFrame
import agenthub.proto.channel.v1.HistoryEntry
import agenthub.proto.channel.v1.HistoryPage
import agenthub.proto.channel.v1.LockResult
import agenthub.proto.channel.v1.NodeStatus
import agenthub.proto.channel.v1.Role
import agenthub.protocol.GrantStatements
import agenthub.protocol.HubContract
import agenthub.protocol.KeyIds
import com.google.protobuf.ByteString
import dev.proflyder.home.core.devicekey.DeviceSignatureFailure
import dev.proflyder.home.core.devicekey.DeviceSignatureResult
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.testing.FakeClock
import dev.proflyder.home.feature.nodes.ContractFixtures
import dev.proflyder.home.feature.nodes.FakeHub
import dev.proflyder.home.feature.nodes.FakeNodeKeys
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodeFixtures.HOUR
import dev.proflyder.home.feature.nodes.guard
import dev.proflyder.home.feature.nodes.model.ClockTrouble
import dev.proflyder.home.feature.nodes.model.GrantOrder
import kotlin.time.Duration.Companion.minutes
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.test.currentTime
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class HubNodeGatewayTest {
    private val record = NodeFixtures.record()
    private val order = GrantOrder(GrantAction.GRANT_ACTION_OPEN, record.clientId, Role.ROLE_OWNER, "t3-owner", HOUR)
    private val keys = FakeNodeKeys()
    private val clock = FakeClock(elapsedNanos = 5)
    private val asked = mutableListOf<ApprovalAsk>()
    private val signs = ApprovalSigner { ask ->
        asked += ask
        DeviceSignatureResult.Signed(byteArrayOf(9))
    }
    private val lasting = order.copy(targetRole = Role.ROLE_ASSISTANT, seconds = 0, isUntilRevoked = true)
    private var statement: GrantStatement.Builder.() -> Unit = {}
    private var accepted: ApprovalAccepted.Builder.() -> Unit = {}
    private val hub = FakeHub(::answer)
    private val gateway = HubNodeGateway(hub, keys, clock)

    @Test
    fun aReadingHasTheAppsAndGrantsWithLocalDeadlines() = runTest {
        val reading = (gateway.read(record) as HubResult.Success).value

        assertEquals("studio", reading.name)
        assertEquals(listOf("t3-owner"), reading.apps.map { it.id })
        assertTrue(reading.apps.single().isRunning)
        assertEquals(60 * NodeFixtures.SECOND_NANOS + 5, reading.grants.single().deadlineNanos)
        assertEquals(record.id, hub.nodes.single().id)
        assertEquals(listOf("tasks" to true), reading.assistantApps.map { it.id to it.isUntilRevoked })
        assertEquals(ClockTrouble.NodeDate, reading.clock)
    }

    @Test
    fun aLargeDifferenceOfTheClocksIsReportedAndAnOlderGuardIsNot() {
        val none = ClockFault.CLOCK_FAULT_UNSPECIFIED
        val own = 20.minutes.inWholeMilliseconds
        assertNull(ClockTrouble.of(none, 0, own))
        assertNull(ClockTrouble.of(none, own + 5.minutes.inWholeMilliseconds, own))
        assertEquals(ClockTrouble.Difference(6.minutes), ClockTrouble.of(none, own - 6.minutes.inWholeMilliseconds, own))
        assertEquals(ClockTrouble.NodeBootClock, ClockTrouble.of(ClockFault.CLOCK_FAULT_BOOT_TIME, 1, own))
    }

    @Test
    fun aStatusOfAnotherMachineIsRefused() = runTest {
        val other = HubNodeGateway(FakeHub { guard { setNodeStatus(status().setNodeId(NodeFixtures.nodeId(2))) } }, keys, clock)

        assertEquals(outOfProtocol(), other.read(record))
    }

    @Test
    fun namesFromTheMachineLoseHiddenCharactersAndLength() {
        assertEquals("abc", plainName(" a\u202Eb\u0000\nc "))
        assertEquals(64, plainName("x".repeat(500)).length)
    }

    @Test
    fun clientsHistoryClosingAndLockingAreMapped() = runTest {
        assertEquals("assistant", (gateway.clients(record) as HubResult.Success).value.single().name)
        val page = (gateway.history(record, 40) as HubResult.Success).value
        assertEquals(30L, page.nextBefore)
        assertEquals(DenyCode.DENY_CODE_LOCKED, page.lines.single().denial)
        assertEquals(NodeFixtures.ASSISTANT_ID, page.lines.single().targetClientId)
        assertEquals("", page.lines.single().clientId)
        assertEquals(HubResult.Success(Unit), gateway.closeOwnGrant(record, "t3-owner"))
        assertEquals(HubResult.Success(Unit), gateway.lock(record))
        assertEquals(40L, hub.requests[1].listHistory.beforeSequence)
        assertEquals("t3-owner", hub.requests[2].closeGrant.appId)
    }

    @Test
    fun anAnswerOfAnotherKindIsRefused() = runTest {
        val confused = HubNodeGateway(FakeHub { guard { setLock(LockResult.getDefaultInstance()) } }, keys, clock)

        assertEquals(outOfProtocol(), confused.read(record))
        assertEquals(outOfProtocol(), confused.clients(record))
        assertEquals(outOfProtocol(), confused.history(record, 0))
        assertEquals(outOfProtocol(), confused.closeOwnGrant(record, "t3-owner"))
        assertEquals(outOfProtocol(), confused.approve(record, order, signs))
        assertTrue(asked.isEmpty())
    }

    @Test
    fun aRecordWithoutItsKeyNeverConnects() = runTest {
        keys.lostChannels += record.channelAlias

        assertEquals(HubResult.Failed(HubFailure.INTERNAL), gateway.read(record))
        assertTrue(hub.nodes.isEmpty())
    }

    @Test
    fun anApprovalSignsTheExactStatementOnTheSameChannel() = runTest {
        val result = gateway.approve(record, order, signs)

        val grant = ((result as HubResult.Success).value as Approval.Accepted).grant
        assertEquals("t3-owner", grant?.appId)
        val envelope = hub.requests.last().approval
        assertEquals(HubContract.GRANT_PAYLOAD_TYPE, envelope.payloadType)
        assertArrayEquals(byteArrayOf(9), envelope.ecdsaP256Der.toByteArray())
        assertArrayEquals(GrantStatements.signedBytes(envelope.payload.toByteArray()), asked.single().signedBytes)
        assertEquals(1, hub.nodes.size)
    }

    @Test
    fun accessUntilRevokedIsOrderedAndAcceptedOnlyAsSuch() = runTest {
        statement = { role = Role.ROLE_ASSISTANT }
        accepted = { grant = lastingGrant() }
        val result = gateway.approve(record, lasting, signs)
        val opened = checkNotNull(((result as HubResult.Success).value as Approval.Accepted).grant)
        assertTrue(opened.isUntilRevoked && opened.isOpen(Long.MAX_VALUE))
        assertTrue(hub.requests.first { it.hasChallenge() }.challenge.untilRevoked)

        accepted = { grant = lastingGrant().toBuilder().setUntilRevoked(false).setRemainingS(HOUR).build() }
        assertEquals(outOfProtocol(), gateway.approve(record, lasting, signs))
        accepted = { grant = lastingGrant() }
        assertEquals(outOfProtocol(), gateway.approve(record, lasting.copy(seconds = HOUR, isUntilRevoked = false), signs))
    }

    @Test
    fun onlyAnAssistantGetsAccessUntilRevoked() = runTest {
        assertEquals(outOfProtocol(), gateway.approve(record, lasting.copy(targetRole = Role.ROLE_OWNER), signs))
        assertTrue(asked.isEmpty())
        val claimed = NodeAnswers(clock).grant(lastingGrant().toBuilder().setRole(Role.ROLE_OWNER).build())
        assertFalse(claimed.isUntilRevoked || claimed.isOpen(clock.elapsedNanos()))
    }

    @Test
    fun aStatementThatIsNotTheOrderIsNeverSigned() = runTest {
        val foreign = KeyIds.digest(byteArrayOf(1))
        val changes = mapOf<String, GrantStatement.Builder.() -> Unit>(
            "node" to { nodeId = NodeFixtures.nodeId(2) },
            "client" to { clientId = NodeFixtures.nodeId(2) },
            "target" to {
                targetClientId = KeyIds.fromDigest(foreign)
                channelKeySha256 = ByteString.copyFrom(foreign)
            },
            "target key" to { channelKeySha256 = ByteString.copyFrom(foreign) },
            "exporter" to { tlsExporter = ByteString.copyFrom(ByteArray(32) { 8 }) },
            "app" to { appId = "terminal" },
            "action" to { action = GrantAction.GRANT_ACTION_RENEW },
            "longer" to { durationS = HOUR + 1 },
            "until revoked" to {
                durationS = 0
                untilRevoked = true
            },
            "nonce" to { nonce = ByteString.copyFrom(ByteArray(8)) },
            "role" to { role = Role.ROLE_UNSPECIFIED },
        )
        changes.forEach { (name, change) ->
            statement = change
            assertEquals(name, outOfProtocol(), gateway.approve(record, order, signs))
        }
        assertTrue(asked.isEmpty())
        assertFalse(hub.requests.any { it.hasApproval() })
    }

    @Test
    fun aStatementWithAnotherRoleThanTheStoredOneIsNeverSigned() = runTest {
        listOf(Role.ROLE_VIEWER, Role.ROLE_ASSISTANT).forEach { other ->
            statement = { role = other }
            assertEquals(HubResult.Success(Approval.OtherRole), gateway.approve(record, order, signs))
        }
        assertTrue(asked.isEmpty())
        assertFalse(hub.requests.any { it.hasApproval() })
    }

    @Test
    fun theContractStatementIsSignedAsTheContractSays() = runTest {
        val payload = ContractFixtures.bytes(ContractFixtures.statement("payload"))
        assertEquals(1, approveContract(payload).size)
        assertArrayEquals(ContractFixtures.bytes(ContractFixtures.statement("signed_bytes")), asked.single().signedBytes)
    }

    @Test
    fun everyRejectedStatementOfTheContractIsNeverSigned() = runTest {
        ContractFixtures.rejectedStatements.forEach { (name, payload) -> assertEquals(name, 0, approveContract(payload).size) }
        assertTrue(asked.isEmpty())
    }

    @Test
    fun aKeyFailureACancelAndALateAnswerSendNothing() = runTest {
        val failed = gateway.approve(record, order) { DeviceSignatureResult.Failed(DeviceSignatureFailure.KEY_INVALIDATED) }
        val cancelled = gateway.approve(record, order) { DeviceSignatureResult.Cancelled }
        val started = currentTime
        val late = gateway.approve(record, order) { awaitCancellation() }

        assertEquals(HubResult.Success(Approval.KeyFailed(DeviceSignatureFailure.KEY_INVALIDATED)), failed)
        assertEquals(HubResult.Success(Approval.Cancelled), cancelled)
        assertEquals(HubResult.Failed(HubFailure.TIMED_OUT), late)
        assertEquals(2.minutes.inWholeMilliseconds, currentTime - started)
        assertFalse(hub.requests.any { it.hasApproval() })
    }

    @Test
    fun anAcceptedAnswerForAnotherGrantIsRefused() = runTest {
        val changes = listOf<ApprovalAccepted.Builder.() -> Unit>(
            { action = GrantAction.GRANT_ACTION_CLOSE },
            { grant = grant.toBuilder().setAppId("terminal").build() },
            { grant = grant.toBuilder().setClientId(NodeFixtures.nodeId(2)).build() },
            { grant = grant.toBuilder().setRemainingS(HOUR + 1).build() },
            { grant = grant.toBuilder().setRemainingS(0).build() },
        )
        changes.forEach { change ->
            accepted = change
            assertEquals(outOfProtocol(), gateway.approve(record, order, signs))
        }
    }

    @Test
    fun closingAndRemovingAClientNeedNoGrantInTheAnswer() = runTest {
        val close = GrantOrder(GrantAction.GRANT_ACTION_CLOSE, record.clientId, Role.ROLE_OWNER, "t3-owner")
        val revoke = GrantOrder(GrantAction.GRANT_ACTION_REVOKE_CLIENT, record.clientId, Role.ROLE_OWNER)

        assertEquals(HubResult.Success(Approval.Accepted(null)), gateway.approve(record, close, signs))
        assertEquals(HubResult.Success(Approval.Accepted(null)), gateway.approve(record, revoke, signs))
    }

    private suspend fun approveContract(payload: ByteArray): List<ClientFrame> {
        val decoded = GrantStatement.parseFrom(ContractFixtures.bytes(ContractFixtures.statement("payload")))
        val contractHub = FakeHub { frame ->
            if (frame.hasChallenge()) guard { setChallenge(challenge(payload)) } else HubResult.Denied(DenyCode.DENY_CODE_LOCKED, 0)
        }
        decoded.tlsExporter.copyTo(contractHub.exporter, 0)
        val contractRecord = record.copy(
            id = ContractFixtures.nodeId,
            keySha256 = ContractFixtures.key("node", "sha256"),
            clientId = decoded.clientId,
        )
        val contractOrder = GrantOrder(decoded.action, decoded.targetClientId, decoded.role, decoded.appId, decoded.durationS, decoded.untilRevoked)
        HubNodeGateway(contractHub, keys, clock).approve(contractRecord, contractOrder, signs)
        return contractHub.requests.filter { it.hasApproval() }
    }

    private fun answer(frame: ClientFrame): HubResult<GuardFrame> = guard {
        when (frame.requestCase) {
            ClientFrame.RequestCase.NODE_STATUS -> setNodeStatus(status())
            ClientFrame.RequestCase.LIST_GRANTS -> setGrants(GrantList.newBuilder().addGrants(grant(60)))
            ClientFrame.RequestCase.LIST_CLIENTS -> setClients(ClientList.newBuilder().addClients(client()))
            ClientFrame.RequestCase.LIST_HISTORY -> setHistory(page())
            ClientFrame.RequestCase.CLOSE_GRANT -> setCloseGrant(CloseGrantResult.getDefaultInstance())
            ClientFrame.RequestCase.LOCK -> setLock(LockResult.getDefaultInstance())
            ClientFrame.RequestCase.CHALLENGE -> setChallenge(challenge(statementFor(frame).toByteArray()))
            else -> setApprovalAccepted(acceptedAnswer())
        }
    }

    private fun status(): NodeStatus.Builder = NodeStatus.newBuilder()
        .setNodeId(record.id)
        .setNodeName("studio")
        .setRole(Role.ROLE_OWNER)
        .addApps(AppStatus.newBuilder().setAppId("t3-owner").setState(AppState.APP_STATE_RUNNING).setMaxDurationS(HOUR))
        .addApps(AppStatus.newBuilder().setAppId("../etc"))
        .addAssistantApps(AppStatus.newBuilder().setAppId("tasks").setUntilRevoked(true))
        .setClockFault(ClockFault.CLOCK_FAULT_WALL_TIME)

    private fun grant(seconds: Int): Grant.Builder =
        Grant.newBuilder().setClientId(record.clientId).setAppId("t3-owner").setRole(Role.ROLE_OWNER).setRemainingS(seconds)

    private fun lastingGrant(): Grant = grant(0).setRole(Role.ROLE_ASSISTANT).setUntilRevoked(true).build()

    private fun client(): EnrolledClient.Builder =
        EnrolledClient.newBuilder().setClientId(NodeFixtures.ASSISTANT_ID).setName("assistant").setRole(Role.ROLE_ASSISTANT)

    private fun page(): HistoryPage.Builder = HistoryPage.newBuilder().setNextBeforeSequence(30).addEntries(
        HistoryEntry.newBuilder().setSequence(31).setDenyCode(DenyCode.DENY_CODE_LOCKED)
            .setClientId("../etc").setTargetClientId(NodeFixtures.ASSISTANT_ID),
    )

    private fun challenge(payload: ByteArray): Challenge.Builder =
        Challenge.newBuilder().setStatement(ByteString.copyFrom(payload)).setExpiresInS(120)

    private fun statementFor(frame: ClientFrame): GrantStatement = GrantStatement.newBuilder()
        .setNodeId(record.id)
        .setClientId(record.clientId)
        .setTargetClientId(frame.challenge.targetClientId)
        .setChannelKeySha256(ByteString.copyFrom(KeyIds.digest(NodeFixtures.identity.publicKeySpki)))
        .setAppId(frame.challenge.appId)
        .setRole(Role.ROLE_OWNER)
        .setAction(frame.challenge.action)
        .setDurationS(frame.challenge.durationS)
        .setUntilRevoked(frame.challenge.untilRevoked)
        .setNonce(ByteString.copyFrom(ByteArray(32) { 3 }))
        .setTlsExporter(ByteString.copyFrom(hub.exporter))
        .setPolicyRevision(1)
        .apply(statement)
        .build()

    private fun acceptedAnswer(): ApprovalAccepted.Builder {
        val action = hub.requests.last { it.hasChallenge() }.challenge.action
        return ApprovalAccepted.newBuilder().setAction(action).setGrant(grant(HOUR)).apply(accepted)
    }
}
