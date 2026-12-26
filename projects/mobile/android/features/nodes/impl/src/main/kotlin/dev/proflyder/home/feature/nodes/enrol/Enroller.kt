package dev.proflyder.home.feature.nodes.enrol

import agenthub.proto.channel.v1.ApprovalKey
import agenthub.proto.channel.v1.ApprovalKeyKind
import agenthub.proto.channel.v1.Attestation
import agenthub.proto.channel.v1.AttestationFormat
import agenthub.proto.channel.v1.Enrol
import agenthub.proto.channel.v1.Enrolled
import agenthub.proto.channel.v1.GuardFrame
import agenthub.proto.channel.v1.PrepareEnrolment
import agenthub.proto.channel.v1.ReplaceApprovalKey
import agenthub.protocol.Enrolment
import agenthub.protocol.EnrolmentKeys
import agenthub.protocol.HubContract
import agenthub.protocol.KeyIds
import com.google.protobuf.ByteString
import dev.proflyder.home.core.hub.HubChannel
import dev.proflyder.home.core.hub.HubConnections
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.hub.map
import dev.proflyder.home.core.hub.then
import dev.proflyder.home.core.model.AppLogger
import dev.proflyder.home.core.model.info
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.proflyder.home.feature.nodes.data.NodeStore
import dev.proflyder.home.feature.nodes.data.StoredNodes
import dev.proflyder.home.feature.nodes.hub.answer
import dev.proflyder.home.feature.nodes.hub.outOfProtocol
import dev.proflyder.home.feature.nodes.hub.plainName
import dev.proflyder.home.feature.nodes.identity.CreatedKey
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import dev.proflyder.home.feature.nodes.identity.PhoneSupport
import dev.proflyder.home.feature.nodes.model.LoopbackPlan
import dev.proflyder.home.feature.nodes.model.NodeProblem
import dev.proflyder.home.feature.nodes.model.NodeRecord
import dev.proflyder.home.feature.nodes.model.problemOrNull
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal sealed interface EnrolOutcome {
    data class Done(val nodeId: String) : EnrolOutcome

    data class Refused(val problem: NodeProblem) : EnrolOutcome

    data object NoKeys : EnrolOutcome

    data object NotSaved : EnrolOutcome

    data object TooManyNodes : EnrolOutcome

    data object ConnectionLost : EnrolOutcome

    data object Expired : EnrolOutcome

    val needsNewInvite: Boolean get() = this == ConnectionLost || this == Expired
}

@SingleIn(AppScope::class)
@Inject
internal class Enroller(
    private val connections: HubConnections,
    private val keys: NodeKeys,
    private val store: NodeStore,
    private val logger: AppLogger,
    @IoDispatcher private val io: CoroutineDispatcher,
) {
    private val turn = Mutex()

    fun support(): PhoneSupport = keys.support()

    suspend fun known(nodeId: String): NodeRecord? = withContext(io) { store.stored()?.let { usable(it, nodeId) } }

    suspend fun deleteUnusedKeys() = turn.withLock { withContext(io) { store.stored()?.let(::sweep) ?: Unit } }

    suspend fun enrol(invite: Invite, onCode: (String) -> Unit): EnrolOutcome = turn.withLock {
        withContext(io) { enrolOnce(invite, onCode) }
    }

    private suspend fun enrolOnce(invite: Invite, onCode: (String) -> Unit): EnrolOutcome {
        val stored = store.stored() ?: return EnrolOutcome.NotSaved
        sweep(stored)
        val existing = usable(stored, invite.node.id)
        var isCodeShown = false
        val showCode = { code: String ->
            isCodeShown = true
            onCode(code)
        }
        val answer = existing?.let { replaceApprovalKey(invite, it, showCode) } ?: enrolNew(invite, stored, showCode)
        val outcome = if (isCodeShown && answer.isLostConnection()) EnrolOutcome.ConnectionLost else answer
        logger.info(TAG, "Enrolment ended: ${outcome::class.simpleName}")
        return outcome
    }

    private fun EnrolOutcome.isLostConnection(): Boolean =
        ((this as? EnrolOutcome.Refused)?.problem as? NodeProblem.Broken)?.reason in LOST

    private fun usable(stored: StoredNodes, nodeId: String): NodeRecord? =
        stored.records.firstOrNull { it.id == nodeId && keys.channel(it.channelAlias) != null }

    private suspend fun enrolNew(invite: Invite, stored: StoredNodes, onCode: (String) -> Unit): EnrolOutcome {
        val previous = stored.records.firstOrNull { it.id == invite.node.id }
        val host = previous?.hostNumber ?: LoopbackPlan.host(stored.nextHost) ?: return EnrolOutcome.TooManyNodes
        val challenge = Enrolment.attestationChallenge(invite.secret)
        val channelKey = keys.createChannelKey(challenge) ?: return EnrolOutcome.NoKeys
        val approvalKey = keys.createApprovalKey(challenge) ?: return dropping(EnrolOutcome.NoKeys, channelKey)
        val identity = keys.channel(channelKey.alias) ?: return dropping(EnrolOutcome.NoKeys, channelKey, approvalKey)
        val answer = connections.useChannel(invite.node, identity) { channel ->
            agreeOnCode(channel, channelKey.publicKeySpki, approvalKey, onCode)
                .then { channel.request(INVITE_LIFETIME) { setEnrol(enrolMessage(invite, channelKey, approvalKey)) } }
                .then { it.answer(GuardFrame.ResponseCase.ENROLLED, GuardFrame::getEnrolled) }
                .then { checked(it, channelKey) }
        }
        if (answer !is HubResult.Success) return dropping(refused(answer), channelKey, approvalKey)
        return saved(recordOf(invite, answer.value, NewNode(host, previous?.ports.orEmpty(), channelKey.alias, approvalKey.alias)))
    }

    private suspend fun replaceApprovalKey(invite: Invite, record: NodeRecord, onCode: (String) -> Unit): EnrolOutcome {
        val identity = keys.channel(record.channelAlias) ?: return EnrolOutcome.NoKeys
        val approvalKey = keys.createApprovalKey(Enrolment.attestationChallenge(invite.secret)) ?: return EnrolOutcome.NoKeys
        val answer = connections.useChannel(invite.node, identity) { channel ->
            agreeOnCode(channel, identity.publicKeySpki, approvalKey, onCode)
                .then { channel.request(INVITE_LIFETIME) { setReplaceApprovalKey(replacement(invite, approvalKey)) } }
                .then { it.answer(GuardFrame.ResponseCase.APPROVAL_KEY_REPLACED) { } }
        }
        if (answer !is HubResult.Success) return dropping(refused(answer), approvalKey)
        return saved(record.copy(approvalAlias = approvalKey.alias, relay = invite.relay))
            .also { keys.delete(record.approvalAlias) }
    }

    private suspend fun agreeOnCode(
        channel: HubChannel,
        channelKeySpki: ByteArray,
        approvalKey: CreatedKey,
        onCode: (String) -> Unit,
    ): HubResult<Unit> {
        val enrolled = EnrolmentKeys(channel.nodeKeySpki, channelKeySpki, approvalKey.publicKeySpki)
        return channel.request { setPrepareEnrolment(commitmentTo(enrolled)) }
            .then { it.answer(GuardFrame.ResponseCase.ENROLMENT_PREPARED, GuardFrame::getEnrolmentPrepared) }
            .then { checkedNonce(it.nonce) }
            .map { nonce -> onCode(enrolled.confirmationCode(nonce)) }
    }

    private fun checkedNonce(nonce: ByteString): HubResult<ByteArray> =
        if (nonce.size() == HubContract.ENROLMENT_NONCE_BYTES) HubResult.Success(nonce.toByteArray()) else outOfProtocol()

    private fun checked(enrolled: Enrolled, channelKey: CreatedKey): HubResult<Enrolled> {
        val ownId = KeyIds.fromDigest(KeyIds.digest(channelKey.publicKeySpki))
        val isValid = enrolled.clientId == ownId && enrolled.appIdsList.all(KeyIds::isAppId)
        return if (isValid) HubResult.Success(enrolled) else outOfProtocol()
    }

    private fun recordOf(invite: Invite, enrolled: Enrolled, place: NewNode): NodeRecord = NodeRecord(
        id = invite.node.id,
        keySha256 = invite.keySha256,
        relay = invite.relay,
        name = plainName(enrolled.nodeName).ifEmpty { invite.node.id.take(SHORT_ID) },
        clientId = enrolled.clientId,
        role = enrolled.role.name,
        ports = LoopbackPlan.ports(place.ports, enrolled.appIdsList),
        hostNumber = place.hostNumber,
        channelAlias = place.channelAlias,
        approvalAlias = place.approvalAlias,
    )

    private suspend fun saved(record: NodeRecord): EnrolOutcome = withContext(NonCancellable) {
        if (store.put(record)) EnrolOutcome.Done(record.id) else EnrolOutcome.NotSaved
    }

    private fun refused(answer: HubResult<*>): EnrolOutcome =
        answer.problemOrNull()?.let(EnrolOutcome::Refused) ?: EnrolOutcome.NotSaved

    private fun dropping(outcome: EnrolOutcome, vararg created: CreatedKey): EnrolOutcome {
        created.forEach { keys.delete(it.alias) }
        return outcome
    }

    private fun sweep(stored: StoredNodes) {
        val named = stored.records.flatMap { it.aliases }.toSet()
        if (named.isNotEmpty()) keys.deleteAllExcept(named)
    }

    private class NewNode(
        val hostNumber: Int,
        val ports: Map<String, Int>,
        val channelAlias: String,
        val approvalAlias: String,
    )

    private companion object {
        const val TAG = "Enroller"
        const val SHORT_ID = 8
        val LOST = setOf(HubFailure.UNREACHABLE, HubFailure.TIMED_OUT, HubFailure.CLOSED, HubFailure.HANDSHAKE, HubFailure.NODE_OFFLINE)
    }
}

private fun commitmentTo(keys: EnrolmentKeys): PrepareEnrolment =
    PrepareEnrolment.newBuilder().setKeyCommitment(ByteString.copyFrom(keys.commitment())).build()

private fun enrolMessage(invite: Invite, channelKey: CreatedKey, approvalKey: CreatedKey): Enrol = Enrol.newBuilder()
    .setSecret(ByteString.copyFrom(invite.secret))
    .setApprovalKey(approvalMessage(approvalKey))
    .setChannelAttestation(attestation(channelKey))
    .setApprovalAttestation(attestation(approvalKey))
    .build()

private fun replacement(invite: Invite, approvalKey: CreatedKey): ReplaceApprovalKey = ReplaceApprovalKey.newBuilder()
    .setSecret(ByteString.copyFrom(invite.secret))
    .setApprovalKey(approvalMessage(approvalKey))
    .setApprovalAttestation(attestation(approvalKey))
    .build()

private fun approvalMessage(key: CreatedKey): ApprovalKey = ApprovalKey.newBuilder()
    .setKind(ApprovalKeyKind.APPROVAL_KEY_KIND_ECDSA_P256)
    .setPublicKey(ByteString.copyFrom(key.publicKeySpki))
    .build()

private fun attestation(key: CreatedKey): Attestation = Attestation.newBuilder()
    .setFormat(AttestationFormat.ATTESTATION_FORMAT_ANDROID_KEY)
    .addAllCertificates(key.certificates.map(ByteString::copyFrom))
    .build()
