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
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import java.net.InetSocketAddress
import kotlin.time.Duration.Companion.nanoseconds
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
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
) {
    val isListening: Boolean get() = link == SessionLink.LISTENING

    fun reachedAgain(deadlineNanos: Long): AccessSession =
        copy(deadlineNanos = deadlineNanos, problem = problem.takeUnless { it is NodeProblem.Broken })
}

@SingleIn(AppScope::class)
@Inject
internal class AccessSessions(
    private val connections: HubConnections,
    private val keys: NodeKeys,
    private val owners: ConnectionOwners,
    private val apps: StockApps,
    private val routes: RelayRoutes,
    private val clock: Clock,
    private val logger: AppLogger,
    private val scope: CoroutineScope,
    @IoDispatcher private val io: CoroutineDispatcher,
) {
    private val mutable = MutableStateFlow<Map<SessionKey, AccessSession>>(emptyMap())
    private val knocked = MutableSharedFlow<SessionKey>(extraBufferCapacity = 16, onBufferOverflow = BufferOverflow.DROP_OLDEST)
    private val refusedNodes = Channel<String>(Channel.CONFLATED)
    private val deadlines = mutableMapOf<SessionKey, Job>()
    private val held = mutableMapOf<SessionKey, HeldAddress>()

    val state: StateFlow<Map<SessionKey, AccessSession>> = mutable.asStateFlow()

    val refusals: Flow<String> = refusedNodes.receiveAsFlow()

    val knocks: Flow<SessionKey> = knocked.asSharedFlow()

    @Synchronized
    fun keepAddresses(records: List<NodeRecord>) {
        val wanted = records.flatMap { record -> record.ports.keys.map { SessionKey(record.id, it) } }.toSet()
        held.keys.filter { it !in wanted }.forEach(::freeAddress)
        records.forEach { record -> record.ports.keys.forEach { holdAddress(record, it) } }
    }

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
        if (key !in mutable.value) return
        held[key]?.connector?.endConnections()
        change(key) { copy(hasStranger = false, problem = null) }
        holdAddress(record, appId)
        showLink(key)
    }

    @Synchronized
    fun end(key: SessionKey) {
        if (key !in mutable.value) return
        mutable.update { it - key }
        deadlines.remove(key)?.cancel()
        held[key]?.connector?.endConnections()
        logger.info(TAG, "The access closed")
    }

    fun endNode(nodeId: String) = keysOf(nodeId).forEach(::end)

    private fun keysOf(nodeId: String): List<SessionKey> = mutable.value.keys.filter { it.nodeId == nodeId }

    private fun openOrExtend(record: NodeRecord, grant: NodeGrant) {
        val key = SessionKey(record.id, grant.appId)
        if (key in mutable.value) return change(key) { reachedAgain(grant.deadlineNanos) }
        val address = record.loopback(grant.appId) ?: return
        holdAddress(record, grant.appId)
        val url = "http://${record.loopbackHost}:${address.port}"
        mutable.update { it + (key to AccessSession(key, record.name, url, grant.deadlineNanos)) }
        showLink(key)
        deadlines[key] = scope.launch(io) {
            awaitDeadline(key)
            end(key)
        }
    }

    private fun holdAddress(record: NodeRecord, appId: String) {
        val key = SessionKey(record.id, appId)
        val address = record.loopback(appId) ?: return
        val current = held[key]
        current?.record = record
        if (current != null && current.serving.isActive && current.address == address) return
        current?.serving?.cancel()
        held[key] = startListening(key, address, record, after = current?.serving)
    }

    private fun startListening(key: SessionKey, address: InetSocketAddress, record: NodeRecord, after: Job?): HeldAddress {
        val current = HeldAddress(address, record)
        current.connector = AppConnector(
            address = address,
            ownerCheck = StockAppOwnerCheck(key.appId, owners, apps),
            events = SessionEvents(key, current),
            dispatcher = io,
            paths = routes.paths,
            hasAccess = { key in mutable.value },
            openApp = { openApp(current.record, key.appId) },
        )
        current.serving = scope.launch(io, CoroutineStart.LAZY) { listen(key, current, after) }
        current.serving.start()
        return current
    }

    private suspend fun listen(key: SessionKey, address: HeldAddress, after: Job?) {
        after?.join()
        address.connector.run()
        linkIs(key, address, SessionLink.ADDRESS_TAKEN)
    }

    @Synchronized
    private fun linkIs(key: SessionKey, address: HeldAddress, link: SessionLink) {
        address.link = link
        showLink(key)
    }

    private fun showLink(key: SessionKey) {
        val link = held[key]?.link ?: return
        change(key) { copy(link = link) }
    }

    private fun freeAddress(key: SessionKey) {
        end(key)
        held.remove(key)?.serving?.cancel()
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

    private class HeldAddress(val address: InetSocketAddress, @Volatile var record: NodeRecord) {
        lateinit var connector: AppConnector
        lateinit var serving: Job
        var link = SessionLink.STARTING
    }

    private inner class SessionEvents(private val key: SessionKey, private val address: HeldAddress) : ConnectorEvents {
        override fun onListening() = linkIs(key, address, SessionLink.LISTENING)

        override fun onRefused(reason: RefusedConnection) {
            logger.info(TAG, "A local connection was refused: $reason")
            if (reason == RefusedConnection.NO_ACCESS) knocked.tryEmit(key)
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
