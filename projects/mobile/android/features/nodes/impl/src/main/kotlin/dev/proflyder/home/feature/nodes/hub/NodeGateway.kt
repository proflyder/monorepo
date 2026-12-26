package dev.proflyder.home.feature.nodes.hub

import agenthub.proto.channel.v1.GrantStatement
import dev.proflyder.home.core.devicekey.DeviceSignatureFailure
import dev.proflyder.home.core.devicekey.DeviceSignatureResult
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.feature.nodes.model.GrantOrder
import dev.proflyder.home.feature.nodes.model.HistorySlice
import dev.proflyder.home.feature.nodes.model.NodeClient
import dev.proflyder.home.feature.nodes.model.NodeGrant
import dev.proflyder.home.feature.nodes.model.NodeReading
import dev.proflyder.home.feature.nodes.model.NodeRecord
import kotlin.time.Duration

internal class ApprovalAsk(
    val record: NodeRecord,
    val statement: GrantStatement,
    val signedBytes: ByteArray,
    val expiresIn: Duration,
)

internal fun interface ApprovalSigner {
    suspend fun sign(ask: ApprovalAsk): DeviceSignatureResult
}

internal sealed interface Approval {
    data class Accepted(val grant: NodeGrant?) : Approval

    data object Cancelled : Approval

    data object OtherRole : Approval

    data class KeyFailed(val reason: DeviceSignatureFailure) : Approval
}

internal val HubResult<Approval>.isAccepted: Boolean
    get() = this is HubResult.Success && value is Approval.Accepted

internal interface NodeGateway {
    suspend fun read(record: NodeRecord): HubResult<NodeReading>

    suspend fun clients(record: NodeRecord): HubResult<List<NodeClient>>

    suspend fun history(record: NodeRecord, before: Long): HubResult<HistorySlice>

    suspend fun approve(record: NodeRecord, order: GrantOrder, signer: ApprovalSigner): HubResult<Approval>

    suspend fun closeOwnGrant(record: NodeRecord, appId: String): HubResult<Unit>

    suspend fun lock(record: NodeRecord): HubResult<Unit>
}
