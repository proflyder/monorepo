package dev.proflyder.home.feature.nodes.access

import agenthub.proto.channel.v1.DenyCode
import dev.proflyder.home.feature.nodes.identity.ApprovalKeyState
import dev.proflyder.home.feature.nodes.model.NodeApp
import dev.proflyder.home.feature.nodes.model.NodeGrant
import dev.proflyder.home.feature.nodes.model.NodeProblem
import dev.proflyder.home.feature.nodes.model.NodeReading
import dev.proflyder.home.feature.nodes.model.NodeRecord

internal data class NodeSnapshot(
    val record: NodeRecord,
    val live: NodeLive = NodeLive(),
) {
    val id: String get() = record.id

    val name: String get() = live.reading?.name?.ifEmpty { null } ?: record.name

    val isRemoved: Boolean get() = live.problem == NodeProblem.Refused(DenyCode.DENY_CODE_NOT_ENROLLED)

    val apps: List<NodeApp> get() = live.reading?.apps.orEmpty()

    fun canOpenAccess(appId: String, nowNanos: Long): Boolean {
        val isReady = live.problem == null && live.reading?.isLocked == false && live.approvalKey == ApprovalKeyState.READY
        return isReady && apps.any { it.id == appId } && ownGrant(appId, nowNanos) == null
    }

    fun ownGrant(appId: String, nowNanos: Long): NodeGrant? =
        ownGrants(nowNanos).firstOrNull { it.appId == appId }

    fun ownGrants(nowNanos: Long): List<NodeGrant> = grantsOf(record.clientId, nowNanos)

    fun grantsOf(clientId: String, nowNanos: Long): List<NodeGrant> =
        live.reading?.grants.orEmpty().filter { it.clientId == clientId && it.isOpen(nowNanos) }
}

internal data class NodeLive(
    val isRefreshing: Boolean = false,
    val reading: NodeReading? = null,
    val problem: NodeProblem? = null,
    val approvalKey: ApprovalKeyState = ApprovalKeyState.READY,
)
