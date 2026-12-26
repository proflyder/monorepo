package dev.proflyder.home.feature.nodes.enrol

import agenthub.proto.channel.v1.ApprovalKeyReplaced
import agenthub.proto.channel.v1.AttestationFormat
import agenthub.proto.channel.v1.ClientFrame
import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.Enrolled
import agenthub.proto.channel.v1.GuardFrame
import agenthub.proto.channel.v1.EnrolmentPrepared
import agenthub.proto.channel.v1.Role
import agenthub.protocol.EnrolmentKeys
import com.google.protobuf.ByteString
import dev.proflyder.home.core.hub.HubChannel
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.testing.FakeAppLogger
import dev.proflyder.home.feature.nodes.ContractFixtures
import dev.proflyder.home.feature.nodes.FakeHub
import dev.proflyder.home.feature.nodes.FakeNodeKeys
import dev.proflyder.home.feature.nodes.FakeNodeStore
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.guard
import dev.proflyder.home.feature.nodes.model.NodeProblem
import dev.proflyder.home.feature.nodes.model.NodeRecord
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class EnrollerTest {
    private val invite = checkNotNull(Invite.parse(ContractFixtures.enrolment("invite")))
    private val keys = FakeNodeKeys()
    private val codes = mutableListOf<String>()
    private var enrolled: Enrolled.Builder.() -> Unit = {}
    private var denial: DenyCode? = null
    private var failure: HubFailure? = null
    private var nonce = ByteArray(32) { 9 }
    private val hub = FakeHub(::answer)

    @Test
    fun aConfirmedEnrolmentSavesTheMachine() = runBlocking {
        val store = FakeNodeStore()

        assertEquals(EnrolOutcome.Done(ContractFixtures.nodeId), enrol(store))

        val record = store.records.value.orEmpty().single()
        assertEquals("studio", record.name)
        assertEquals(mapOf("t3-owner" to 42_100), record.ports)
        assertEquals(setOf("nodes.channel.new", "nodes.approval.new1"), record.aliases)
        assertEquals(invite.relay, record.relay)
        assertTrue(keys.deleted.isEmpty())
    }

    @Test
    fun theRequestCarriesTheSecretBothAttestationsAndTheContractChallenge() = runBlocking {
        enrol(FakeNodeStore())

        val request = hub.requests.last().enrol
        assertArrayEquals(invite.secret, request.secret.toByteArray())
        assertEquals(AttestationFormat.ATTESTATION_FORMAT_ANDROID_KEY, request.channelAttestation.format)
        assertEquals(1, request.approvalAttestation.certificatesCount)
        val challenge = ContractFixtures.bytes(ContractFixtures.enrolment("attestation_challenge"))
        keys.challenges.forEach { assertArrayEquals(challenge, it) }
        assertEquals(listOf(HubChannel.REPLY_TIMEOUT, INVITE_LIFETIME), hub.timeouts)
    }

    @Test
    fun theCommitmentGoesFirstAndTheCodeCoversTheAnswerAndAllThreeKeys() = runBlocking {
        denial = DenyCode.DENY_CODE_ENROLMENT_REFUSED
        enrol(FakeNodeStore())

        val enrolling = EnrolmentKeys(NodeFixtures.nodeKey(), NodeFixtures.identity.publicKeySpki, byteArrayOf(4, 5, 6))
        assertArrayEquals(enrolling.commitment(), hub.requests.first().prepareEnrolment.keyCommitment.toByteArray())
        assertEquals(listOf(enrolling.confirmationCode(nonce)), codes)
        assertEquals(2, hub.requests.size)
    }

    @Test
    fun withoutAValidNonceNoCodeIsShownAndTheSecretStaysHere() = runBlocking {
        nonce = ByteArray(31)

        listOf(FakeNodeStore(), FakeNodeStore(known())).forEach { store ->
            assertEquals(EnrolOutcome.Refused(NodeProblem.Broken(HubFailure.PROTOCOL)), enrol(store))
        }
        assertTrue(codes.isEmpty())
        assertTrue(hub.requests.all { it.hasPrepareEnrolment() })
    }

    @Test
    fun aConnectionLostAfterTheCodeNeedsANewInviteButOneBeforeItDoesNot() = runBlocking {
        listOf(HubFailure.CLOSED, HubFailure.TIMED_OUT, HubFailure.UNREACHABLE, HubFailure.HANDSHAKE)
            .forEach { assertLossAroundTheCode(it) }
    }

    private suspend fun assertLossAroundTheCode(reason: HubFailure) {
        hub.failure = null
        failure = reason
        assertEquals(EnrolOutcome.ConnectionLost, enrol(FakeNodeStore()))
        assertEquals(EnrolOutcome.ConnectionLost, enrol(FakeNodeStore(known())))
        hub.failure = reason
        assertEquals(EnrolOutcome.Refused(NodeProblem.Broken(reason)), enrol(FakeNodeStore()))
    }

    @Test
    fun aRefusalDeletesBothNewKeys() = runBlocking {
        denial = DenyCode.DENY_CODE_ENROLMENT_REFUSED
        val store = FakeNodeStore()

        val refused = EnrolOutcome.Refused(NodeProblem.Refused(DenyCode.DENY_CODE_ENROLMENT_REFUSED))
        assertEquals(refused, enrol(store))
        assertEquals(listOf("nodes.channel.new", "nodes.approval.new1"), keys.deleted)
        assertTrue(store.records.value.orEmpty().isEmpty())
    }

    @Test
    fun anAnswerForAnotherKeyOrWithABadAppIsRefused() = runBlocking {
        listOf<Enrolled.Builder.() -> Unit>({ clientId = NodeFixtures.nodeId(2) }, { addAppIds("../x") }).forEach { change ->
            enrolled = change
            assertEquals(EnrolOutcome.Refused(NodeProblem.Broken(HubFailure.PROTOCOL)), enrol(FakeNodeStore()))
        }
    }

    @Test
    fun missingKeysStopBeforeAnyConnection() = runBlocking {
        keys.createsApproval = false
        assertEquals(EnrolOutcome.NoKeys, enrol(FakeNodeStore()))
        assertEquals(listOf("nodes.channel.new"), keys.deleted)

        keys.createsChannel = false
        assertEquals(EnrolOutcome.NoKeys, enrol(FakeNodeStore()))
        assertTrue(hub.nodes.isEmpty())
    }

    @Test
    fun aFailedSaveIsReported() = runBlocking {
        val store = FakeNodeStore().apply { saves = false }

        assertEquals(EnrolOutcome.NotSaved, enrol(store))
    }

    @Test
    fun aKnownMachineGetsOnlyANewApprovalKey() = runBlocking {
        val known = known()
        val store = FakeNodeStore(known)

        assertEquals(EnrolOutcome.Done(known.id), enrol(store))

        val record = store.records.value.orEmpty().single()
        assertEquals(known.channelAlias, record.channelAlias)
        assertEquals("nodes.approval.new1", record.approvalAlias)
        assertEquals(listOf(known.approvalAlias), keys.deleted)
        assertTrue(hub.requests.last().hasReplaceApprovalKey())
    }

    @Test
    fun aRefusedReplacementKeepsTheOldKey() = runBlocking {
        denial = DenyCode.DENY_CODE_ENROLMENT_REFUSED
        val known = known()
        val store = FakeNodeStore(known)

        enrol(store)

        assertEquals(listOf(known), store.records.value)
        assertEquals(listOf("nodes.approval.new1"), keys.deleted)
    }

    @Test
    fun aUsedUpRangeOfHostsStopsBeforeAnyConnection() = runBlocking {
        val last = NodeFixtures.record().copy(hostNumber = 254)
        val store = FakeNodeStore(last)
        store.remove(last.id)

        assertEquals(EnrolOutcome.TooManyNodes, enrol(store))
        assertTrue(hub.nodes.isEmpty())
    }

    @Test
    fun aForgottenMachineLeavesItsHostUnused() = runBlocking {
        val forgotten = NodeFixtures.record(4)
        val store = FakeNodeStore(forgotten)
        store.remove(forgotten.id)
        enrol(store)

        assertEquals(forgotten.hostNumber + 1, store.records.value.orEmpty().single().hostNumber)
    }

    @Test
    fun aSavedMachineWithoutItsKeyIsEnrolledAgainOnTheSameHost() = runBlocking {
        val known = known().copy(hostNumber = 7, ports = mapOf("editor" to 42_100))
        keys.lostChannels += known.channelAlias
        val store = FakeNodeStore(known)

        assertEquals(EnrolOutcome.Done(known.id), enrol(store))

        val record = store.records.value.orEmpty().single()
        assertEquals(7, record.hostNumber)
        assertEquals(known.ports + ("t3-owner" to 42_101), record.ports)
        assertEquals("nodes.channel.new", record.channelAlias)
        assertTrue(hub.requests.last().hasEnrol())
    }

    @Test
    fun theSweepKeepsTheKeysOfEverySavedMachine() = runBlocking {
        val known = known()
        keys.lostChannels += known.channelAlias
        enroller(FakeNodeStore(known)).deleteUnusedKeys()

        assertEquals(listOf(known.aliases), keys.sweeps)
    }

    @Test
    fun anUnreadableOrEmptyListSweepsNothing() = runBlocking {
        val unreadable = FakeNodeStore(known()).apply { reads = false }
        enroller(unreadable).deleteUnusedKeys()
        assertEquals(EnrolOutcome.NotSaved, enrol(unreadable))
        enroller(FakeNodeStore()).deleteUnusedKeys()

        assertTrue(keys.sweeps.isEmpty())
        assertTrue(hub.nodes.isEmpty())
    }

    private fun known(): NodeRecord =
        NodeFixtures.record().copy(id = ContractFixtures.nodeId, keySha256 = ContractFixtures.key("node", "sha256"))

    private fun enroller(store: FakeNodeStore) = Enroller(hub, keys, store, FakeAppLogger(), Dispatchers.IO)

    private suspend fun enrol(store: FakeNodeStore): EnrolOutcome = enroller(store).enrol(invite) { codes += it }

    private fun answer(frame: ClientFrame): HubResult<GuardFrame> {
        if (frame.hasPrepareEnrolment()) return guard { setEnrolmentPrepared(prepared()) }
        denial?.let { return HubResult.Denied(it, 0) }
        failure?.let { return HubResult.Failed(it) }
        if (frame.hasReplaceApprovalKey()) return guard { setApprovalKeyReplaced(ApprovalKeyReplaced.getDefaultInstance()) }
        return guard { setEnrolled(enrolledAnswer()) }
    }

    private fun prepared() = EnrolmentPrepared.newBuilder().setNonce(ByteString.copyFrom(nonce))

    private fun enrolledAnswer(): Enrolled.Builder = Enrolled.newBuilder()
        .setClientId(NodeFixtures.clientId)
        .setRole(Role.ROLE_OWNER)
        .setNodeName("studio")
        .addAppIds("t3-owner")
        .apply(enrolled)
}
