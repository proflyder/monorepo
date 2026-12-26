package dev.proflyder.home.feature.nodes.hub

import agenthub.proto.channel.v1.AppState
import agenthub.proto.channel.v1.AppStatus
import agenthub.proto.channel.v1.EnrolledClient
import agenthub.proto.channel.v1.Grant
import agenthub.proto.channel.v1.HistoryEntry
import agenthub.proto.channel.v1.HistoryPage
import agenthub.proto.channel.v1.NodeStatus
import agenthub.proto.channel.v1.Role
import agenthub.protocol.KeyIds
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.feature.nodes.model.ClockTrouble
import dev.proflyder.home.feature.nodes.model.HistoryLine
import dev.proflyder.home.feature.nodes.model.HistorySlice
import dev.proflyder.home.feature.nodes.model.NodeApp
import dev.proflyder.home.feature.nodes.model.NodeClient
import dev.proflyder.home.feature.nodes.model.NodeGrant
import dev.proflyder.home.feature.nodes.model.NodeReading
import kotlin.time.Duration.Companion.seconds

internal class NodeAnswers(private val clock: Clock) {
    fun reading(status: NodeStatus, grants: List<Grant>): NodeReading = NodeReading(
        name = plainName(status.nodeName),
        isLocked = status.locked,
        role = status.role,
        apps = apps(status.appsList),
        grants = grants.map(::grant),
        guardVersion = plainName(status.guardVersion),
        assistantApps = apps(status.assistantAppsList),
        clock = ClockTrouble.of(status.clockFault, status.atUnixMs, clock.wallMillis()),
    )

    fun grant(grant: Grant): NodeGrant = NodeGrant(
        clientId = grant.clientId,
        appId = grant.appId,
        role = grant.role,
        deadlineNanos = clock.elapsedNanos() + grant.remainingS.coerceAtLeast(0).seconds.inWholeNanoseconds,
        isUntilRevoked = grant.untilRevoked && grant.role == Role.ROLE_ASSISTANT,
    )

    fun client(client: EnrolledClient): NodeClient =
        NodeClient(client.clientId, plainName(client.name), client.role, client.lastSeenUnixMs)

    fun history(page: HistoryPage): HistorySlice =
        HistorySlice(page.entriesList.map(::line), page.nextBeforeSequence)

    private fun apps(statuses: List<AppStatus>): List<NodeApp> = statuses.filter { KeyIds.isAppId(it.appId) }.map(::app)

    private fun app(status: AppStatus): NodeApp =
        NodeApp(status.appId, status.state == AppState.APP_STATE_RUNNING, status.maxDurationS.coerceAtLeast(0), status.untilRevoked)

    private fun line(entry: HistoryEntry): HistoryLine = HistoryLine(
        sequence = entry.sequence,
        atMillis = entry.atUnixMs,
        clientName = plainName(entry.clientName),
        appId = entry.appId,
        action = entry.action,
        isAllowed = entry.allowed,
        denial = entry.denyCode,
        seconds = entry.durationS.coerceAtLeast(0),
        clientId = clientId(entry.clientId),
        targetClientId = clientId(entry.targetClientId),
    )
}

private fun clientId(text: String): String = text.takeIf(KeyIds::isId).orEmpty()

internal fun plainName(text: String): String =
    text.filterNot(::isHidden).trim().take(MAX_NAME_CHARS)

private fun isHidden(char: Char): Boolean = char.isISOControl() || char.category == CharCategory.FORMAT

private const val MAX_NAME_CHARS = 64
