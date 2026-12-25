package dev.proflyder.home.feature.nodes.connector

import agenthub.proto.channel.v1.DenyCode
import dev.proflyder.home.core.hub.AppStream
import dev.proflyder.home.core.hub.HubConnections
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.hub.connector.AppConnector
import dev.proflyder.home.core.hub.connector.ConnectorEvents
import dev.proflyder.home.core.hub.connector.RefusedConnection
import dev.proflyder.home.core.model.AppLogger
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.model.info
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import dev.proflyder.home.feature.nodes.model.NodeGrant
import dev.proflyder.home.feature.nodes.model.NodeProblem
import dev.proflyder.home.feature.nodes.model.NodeRecord
import dev.proflyder.home.feature.vpn.VpnHold
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlin.time.Duration.Companion.nanoseconds
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch

internal data class SessionKey(val nodeId: String, val appId: String)

internal enum class SessionLink {
    STARTING,
    LISTENING,
    ADDRESS_TAKEN,
}

internal data class AccessSession(
    val key: SessionKey,
    val nodeName: String,
    val address: String,
    val deadlineNanos: Long,
    val link: SessionLink = SessionLink.STARTING,
    val hasStranger: Boolean = false,
    val problem: NodeProblem? = null,
)

@SingleIn(AppScope::class)
@Inject
internal class AccessSessions(
    private val connections: HubConnections,
    private val keys: NodeKeys,
    private val owners: ConnectionOwners,
    private val apps: StockApps,
    private val hold: VpnHold,
    private val clock: Clock,
    private val logger: AppLogger,
    private val scope: CoroutineScope,
    @IoDispatcher private val io: CoroutineDispatcher,
) {
    private val mutable = MutableStateFlow<Map<SessionKey, AccessSession>>(emptyMap())
    private val refusedNodes = Channel<String>(Channel.CONFLATED)
    private val jobs = mutableMapOf<SessionKey, Job>()

    val state: StateFlow<Map<SessionKey, AccessSession>> = mutable.asStateFlow()

    val refusals: Flow<String> = refusedNodes.receiveAsFlow()

    @Synchronized
    fun follow(record: NodeRecord, ownGrants: List<NodeGrant>) {
        val now = clock.elapsedNanos()
        val open = ownGrants.filter { it.isOpen(now) && apps.state(it.appId) == StockAppState.READY }
        val wanted = open.map { SessionKey(record.id, it.appId) }.toSet()
        keysOf(record.id).filter { it !in wanted }.forEach(::end)
        open.forEach { openOrExtend(record, it) }
    }

    @Synchronized
    fun restart(record: NodeRecord, appId: String) {
        val key = SessionKey(record.id, appId)
        val session = mutable.value[key] ?: return
        hold.acquire()
        launchSession(record, session.copy(link = SessionLink.STARTING, hasStranger = false, problem = null))
    }

    @Synchronized
    fun end(key: SessionKey) {
        if (key !in mutable.value) return
        mutable.update { it - key }
        jobs[key]?.cancel()
        logger.info(TAG, "The connector closed")
        if (mutable.value.isEmpty()) hold.release()
    }

    fun endNode(nodeId: String) = keysOf(nodeId).forEach(::end)

    private fun keysOf(nodeId: String): List<SessionKey> = mutable.value.keys.filter { it.nodeId == nodeId }

    private fun openOrExtend(record: NodeRecord, grant: NodeGrant) {
        val key = SessionKey(record.id, grant.appId)
        if (key in mutable.value) return change(key) { copy(deadlineNanos = grant.deadlineNanos) }
        val address = record.loopback(grant.appId) ?: return
        if (mutable.value.isEmpty()) hold.acquire()
        val url = "http://${record.loopbackHost}:${address.port}"
        launchSession(record, AccessSession(key, record.name, url, grant.deadlineNanos))
    }

    private fun launchSession(record: NodeRecord, session: AccessSession) {
        mutable.update { it + (session.key to session) }
        val previous = jobs[session.key]
        jobs[session.key] = scope.launch(io) {
            previous?.cancelAndJoin()
            listenUntilDeadline(record, session.key)
            end(session.key)
        }
    }

    private suspend fun listenUntilDeadline(record: NodeRecord, key: SessionKey) = coroutineScope {
        val serving = launch { listen(record, key) }
        awaitDeadline(key)
        serving.cancel()
    }

    private suspend fun listen(record: NodeRecord, key: SessionKey) {
        val address = record.loopback(key.appId) ?: return
        AppConnector(
            address = address,
            ownerCheck = StockAppOwnerCheck(key.appId, owners, apps),
            events = SessionEvents(key),
            dispatcher = io,
            openApp = { openApp(record, key.appId) },
        ).run()
        change(key) { copy(link = SessionLink.ADDRESS_TAKEN) }
    }

    private suspend fun openApp(record: NodeRecord, appId: String): HubResult<AppStream> {
        val node = record.hubNode()
        val identity = keys.channel(record.channelAlias)
        if (node == null || identity == null) return HubResult.Failed(HubFailure.INTERNAL)
        return connections.openApp(node, identity, appId)
    }

    private suspend fun awaitDeadline(key: SessionKey) {
        var left = timeLeft(key)
        while (left.isPositive()) {
            delay(minOf(left, DEADLINE_STEP))
            left = timeLeft(key)
        }
    }

    private fun timeLeft(key: SessionKey) =
        ((mutable.value[key]?.deadlineNanos ?: 0) - clock.elapsedNanos()).nanoseconds

    private fun change(key: SessionKey, change: AccessSession.() -> AccessSession) =
        mutable.update { sessions -> sessions[key]?.let { sessions + (key to it.change()) } ?: sessions }

    private inner class SessionEvents(private val key: SessionKey) : ConnectorEvents {
        override fun onListening() = change(key) { copy(link = SessionLink.LISTENING) }

        override fun onRefused(reason: RefusedConnection) {
            logger.info(TAG, "A local connection was refused: $reason")
            if (reason == RefusedConnection.NOT_THE_APP) change(key) { copy(hasStranger = true) }
        }

        override fun onOpened(remainingSeconds: Int) {
            val deadline = clock.elapsedNanos() + remainingSeconds.seconds.inWholeNanoseconds
            change(key) { copy(deadlineNanos = deadline, problem = null, hasStranger = false) }
        }

        override fun onDenied(code: DenyCode) {
            logger.info(TAG, "The machine refused a stream: $code")
            change(key) { copy(problem = NodeProblem.Refused(code)) }
            if (code !in ACCESS_IS_GONE) return
            end(key)
            refusedNodes.trySend(key.nodeId)
        }

        override fun onUnreachable(reason: HubFailure) = change(key) { copy(problem = NodeProblem.Broken(reason)) }
    }

    private companion object {
        const val TAG = "AccessSessions"
        val DEADLINE_STEP = 5.seconds
        val ACCESS_IS_GONE = setOf(
            DenyCode.DENY_CODE_NO_GRANT,
            DenyCode.DENY_CODE_LOCKED,
            DenyCode.DENY_CODE_NOT_ENROLLED,
            DenyCode.DENY_CODE_APP_UNKNOWN,
            DenyCode.DENY_CODE_ROLE_FORBIDDEN,
        )
    }
}
