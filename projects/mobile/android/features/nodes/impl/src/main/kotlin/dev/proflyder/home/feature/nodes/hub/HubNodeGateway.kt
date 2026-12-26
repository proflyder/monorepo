package dev.proflyder.home.feature.nodes.hub

import agenthub.proto.channel.v1.ApprovalAccepted
import agenthub.proto.channel.v1.Challenge
import agenthub.proto.channel.v1.ChallengeRequest
import agenthub.proto.channel.v1.CloseGrant
import agenthub.proto.channel.v1.GetNodeStatus
import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.GrantStatement
import agenthub.proto.channel.v1.GuardFrame
import agenthub.proto.channel.v1.ListClients
import agenthub.proto.channel.v1.ListGrants
import agenthub.proto.channel.v1.ListHistory
import agenthub.proto.channel.v1.Lock
import agenthub.proto.channel.v1.NodeStatus
import agenthub.proto.channel.v1.SignedEnvelope
import agenthub.protocol.GrantStatements
import agenthub.protocol.HubContract
import com.google.protobuf.ByteString
import dev.proflyder.home.core.devicekey.DeviceSignatureResult
import dev.proflyder.home.core.hub.HubChannel
import dev.proflyder.home.core.hub.HubConnections
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.hub.map
import dev.proflyder.home.core.hub.then
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import dev.proflyder.home.feature.nodes.model.GrantOrder
import dev.proflyder.home.feature.nodes.model.HistorySlice
import dev.proflyder.home.feature.nodes.model.NodeClient
import dev.proflyder.home.feature.nodes.model.NodeReading
import dev.proflyder.home.feature.nodes.model.NodeRecord
import dev.zacsweers.metro.Inject
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.withTimeoutOrNull

@Inject
internal class HubNodeGateway(
    private val connections: HubConnections,
    private val keys: NodeKeys,
    clock: Clock,
) : NodeGateway {
    private val answers = NodeAnswers(clock)

    override suspend fun read(record: NodeRecord): HubResult<NodeReading> = onChannel(record) { channel ->
        channel.request { setNodeStatus(GetNodeStatus.getDefaultInstance()) }
            .then { statusOf(it, record) }
            .then { status -> withGrants(channel, status) }
    }

    override suspend fun clients(record: NodeRecord): HubResult<List<NodeClient>> = onChannel(record) { channel ->
        channel.request { setListClients(ListClients.getDefaultInstance()) }
            .then { it.answer(GuardFrame.ResponseCase.CLIENTS, GuardFrame::getClients) }
            .map { list -> list.clientsList.map(answers::client) }
    }

    override suspend fun history(record: NodeRecord, before: Long): HubResult<HistorySlice> = onChannel(record) { channel ->
        channel.request { setListHistory(ListHistory.newBuilder().setBeforeSequence(before).setPageSize(HISTORY_PAGE)) }
            .then { it.answer(GuardFrame.ResponseCase.HISTORY, GuardFrame::getHistory) }
            .map(answers::history)
    }

    override suspend fun approve(record: NodeRecord, order: GrantOrder, signer: ApprovalSigner): HubResult<Approval> =
        onChannel(record) { channel -> SignedOrder(channel, record, order).run(signer) }

    override suspend fun closeOwnGrant(record: NodeRecord, appId: String): HubResult<Unit> = onChannel(record) { channel ->
        channel.request { setCloseGrant(CloseGrant.newBuilder().setAppId(appId)) }
            .then { it.answer(GuardFrame.ResponseCase.CLOSE_GRANT) { } }
    }

    override suspend fun lock(record: NodeRecord): HubResult<Unit> = onChannel(record) { channel ->
        channel.request { setLock(Lock.getDefaultInstance()) }
            .then { it.answer(GuardFrame.ResponseCase.LOCK) { } }
    }

    private suspend fun <T> onChannel(record: NodeRecord, block: suspend (HubChannel) -> HubResult<T>): HubResult<T> {
        val node = record.hubNode()
        val identity = keys.channel(record.channelAlias)
        if (node == null || identity == null) return HubResult.Failed(HubFailure.INTERNAL)
        return connections.useChannel(node, identity, block)
    }

    private fun statusOf(reply: GuardFrame, record: NodeRecord): HubResult<NodeStatus> =
        reply.answer(GuardFrame.ResponseCase.NODE_STATUS, GuardFrame::getNodeStatus)
            .then { status -> if (status.nodeId == record.id) HubResult.Success(status) else outOfProtocol() }

    private suspend fun withGrants(channel: HubChannel, status: NodeStatus): HubResult<NodeReading> =
        channel.request { setListGrants(ListGrants.getDefaultInstance()) }
            .then { it.answer(GuardFrame.ResponseCase.GRANTS, GuardFrame::getGrants) }
            .map { answers.reading(status, it.grantsList) }

    private inner class SignedOrder(
        private val channel: HubChannel,
        private val record: NodeRecord,
        private val order: GrantOrder,
    ) {
        private val request: ChallengeRequest = ChallengeRequest.newBuilder()
            .setAction(order.action)
            .setTargetClientId(order.targetClientId)
            .setAppId(order.appId)
            .setDurationS(order.seconds)
            .setUntilRevoked(order.isUntilRevoked)
            .build()

        suspend fun run(signer: ApprovalSigner): HubResult<Approval> =
            channel.request { setChallenge(request) }
                .then { it.answer(GuardFrame.ResponseCase.CHALLENGE, GuardFrame::getChallenge) }
                .then { sign(it, signer) }

        private suspend fun sign(challenge: Challenge, signer: ApprovalSigner): HubResult<Approval> {
            val payload = challenge.statement.toByteArray()
            val statement = checkedStatement(payload) ?: return outOfProtocol()
            if (statement.role != order.targetRole) return HubResult.Success(Approval.OtherRole)
            val lifetime = challenge.expiresInS.seconds
            val ask = ApprovalAsk(record, statement, GrantStatements.signedBytes(payload), lifetime)
            return when (val signature = withTimeoutOrNull(lifetime) { signer.sign(ask) }) {
                is DeviceSignatureResult.Signed -> send(challenge.statement, signature.signature)
                is DeviceSignatureResult.Failed -> HubResult.Success(Approval.KeyFailed(signature.reason))
                DeviceSignatureResult.Cancelled -> HubResult.Success(Approval.Cancelled)
                null -> HubResult.Failed(HubFailure.TIMED_OUT)
            }
        }

        private fun checkedStatement(payload: ByteArray): GrantStatement? = runCatching {
            GrantStatements.decode(payload).also {
                GrantStatements.requireAnswer(it, request, record.id, record.clientId, channel.exporter)
            }
        }.getOrNull()

        private suspend fun send(payload: ByteString, signature: ByteArray): HubResult<Approval> {
            val envelope = SignedEnvelope.newBuilder()
                .setPayloadType(HubContract.GRANT_PAYLOAD_TYPE)
                .setPayload(payload)
                .setEcdsaP256Der(ByteString.copyFrom(signature))
            return channel.request { setApproval(envelope) }
                .then { it.answer(GuardFrame.ResponseCase.APPROVAL_ACCEPTED, GuardFrame::getApprovalAccepted) }
                .then(::accepted)
        }

        private fun accepted(answer: ApprovalAccepted): HubResult<Approval> = when {
            answer.action != order.action -> outOfProtocol()
            !order.action.givesAccess -> HubResult.Success(Approval.Accepted(null))
            isOrderedGrant(answer) -> HubResult.Success(Approval.Accepted(answers.grant(answer.grant)))
            else -> outOfProtocol()
        }

        private fun isOrderedGrant(answer: ApprovalAccepted): Boolean {
            val grant = answer.grant
            val isSame = grant.clientId == order.targetClientId && grant.appId == order.appId
            val hasTerm = if (order.isUntilRevoked) grant.remainingS == 0 else grant.remainingS in 1..order.seconds
            return isSame && hasTerm && grant.untilRevoked == order.isUntilRevoked
        }
    }

    private companion object {
        const val HISTORY_PAGE = 32
    }
}

private val GrantAction.givesAccess: Boolean
    get() = this == GrantAction.GRANT_ACTION_OPEN || this == GrantAction.GRANT_ACTION_RENEW

internal inline fun <T> GuardFrame.answer(expected: GuardFrame.ResponseCase, read: (GuardFrame) -> T): HubResult<T> =
    if (responseCase == expected) HubResult.Success(read(this)) else outOfProtocol()

internal fun outOfProtocol(): HubResult<Nothing> = HubResult.Failed(HubFailure.PROTOCOL)
