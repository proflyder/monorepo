package dev.proflyder.home.feature.nodes.model

import agenthub.proto.channel.v1.AuditAction
import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.Role
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import kotlin.time.Duration
import kotlin.time.Duration.Companion.nanoseconds

internal data class NodeApp(
    val id: String,
    val isRunning: Boolean,
    val maxSeconds: Int,
    val isUntilRevoked: Boolean = false,
)

internal data class NodeGrant(
    val clientId: String,
    val appId: String,
    val role: Role,
    val deadlineNanos: Long,
    val isUntilRevoked: Boolean = false,
) {
    fun left(nowNanos: Long): Duration = (deadlineNanos - nowNanos).coerceAtLeast(0).nanoseconds

    fun isOpen(nowNanos: Long): Boolean = isUntilRevoked || deadlineNanos > nowNanos
}

internal data class NodeReading(
    val name: String,
    val isLocked: Boolean,
    val role: Role,
    val apps: List<NodeApp>,
    val grants: List<NodeGrant>,
    val guardVersion: String,
    val assistantApps: List<NodeApp> = emptyList(),
    val clock: ClockTrouble? = null,
)

internal data class NodeClient(
    val id: String,
    val name: String,
    val role: Role,
    val seenAtMillis: Long,
)

internal data class HistoryLine(
    val sequence: Long,
    val atMillis: Long,
    val clientName: String,
    val appId: String,
    val action: AuditAction,
    val isAllowed: Boolean,
    val denial: DenyCode,
    val seconds: Int,
    val clientId: String = "",
    val targetClientId: String = "",
)

internal data class HistorySlice(val lines: List<HistoryLine>, val nextBefore: Long)

internal data class GrantOrder(
    val action: GrantAction,
    val targetClientId: String,
    val targetRole: Role,
    val appId: String = "",
    val seconds: Int = 0,
    val isUntilRevoked: Boolean = false,
)

internal sealed interface NodeProblem {
    data class Refused(val code: DenyCode) : NodeProblem

    data class Broken(val reason: HubFailure) : NodeProblem
}

internal fun HubResult<*>.problemOrNull(): NodeProblem? = when (this) {
    is HubResult.Success -> null
    is HubResult.Denied -> NodeProblem.Refused(code)
    is HubResult.Failed -> NodeProblem.Broken(reason)
}
