package dev.proflyder.home.feature.nodes.access

import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.GrantAction
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.proflyder.home.feature.nodes.NodesPresence
import dev.proflyder.home.feature.nodes.connector.AccessSessions
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.data.NodeStore
import dev.proflyder.home.feature.nodes.enrol.Enroller
import dev.proflyder.home.feature.nodes.hub.Approval
import dev.proflyder.home.feature.nodes.hub.ApprovalSigner
import dev.proflyder.home.feature.nodes.hub.NodeGateway
import dev.proflyder.home.feature.nodes.hub.isAccepted
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import dev.proflyder.home.feature.nodes.model.GrantOrder
import dev.proflyder.home.feature.nodes.model.HistorySlice
import dev.proflyder.home.feature.nodes.model.LoopbackPlan
import dev.proflyder.home.feature.nodes.model.NodeClient
import dev.proflyder.home.feature.nodes.model.NodeGrant
import dev.proflyder.home.feature.nodes.model.NodeReading
import dev.proflyder.home.feature.nodes.model.NodeRecord
import dev.proflyder.home.feature.nodes.model.problemOrNull
import dev.proflyder.home.feature.nodes.tap.AccessQuiet
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import java.util.concurrent.ConcurrentHashMap
import kotlin.time.Duration.Companion.minutes
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

@SingleIn(AppScope::class)
@Inject
internal class NodeBoard(
    private val store: NodeStore,
    private val gateway: NodeGateway,
    private val keys: NodeKeys,
    private val sessions: AccessSessions,
    private val enroller: Enroller,
    private val quiet: AccessQuiet,
    private val clock: Clock,
    private val scope: CoroutineScope,
    @IoDispatcher private val io: CoroutineDispatcher,
) : NodesPresence, AppStartable {
    private val live = MutableStateFlow<Map<String, NodeLive>>(emptyMap())
    private val closing = MutableStateFlow<Set<SessionKey>>(emptySet())
    private val turns = ConcurrentHashMap<String, Mutex>()

    val nodes: StateFlow<List<NodeSnapshot>?> = combine(store.records, live, ::snapshots)
        .stateIn(scope, SharingStarted.Eagerly, null)

    override val enrolled: StateFlow<Boolean> = store.records
        .map { !it.isNullOrEmpty() }
        .stateIn(scope, SharingStarted.Eagerly, false)

    override fun start() {
        scope.launch { enroller.deleteUnusedKeys() }
        scope.launch { store.records.filterNotNull().collect(sessions::keepAddresses) }
        scope.launch { sessions.refusals.collect(::refresh) }
    }

    fun snapshot(nodeId: String): NodeSnapshot? =
        record(nodeId)?.let { NodeSnapshot(it, live.value[it.id] ?: NodeLive()) }

    suspend fun refreshAll() = coroutineScope {
        records().map { async { refresh(it.id) } }.awaitAll()
        Unit
    }

    suspend fun refresh(nodeId: String) = inTurn(nodeId) { read(nodeId) }

    suspend fun clients(nodeId: String): HubResult<List<NodeClient>>? = record(nodeId)?.let { gateway.clients(it) }

    suspend fun history(nodeId: String, before: Long): HubResult<HistorySlice>? =
        record(nodeId)?.let { gateway.history(it, before) }

    suspend fun approve(nodeId: String, order: GrantOrder, signer: ApprovalSigner): HubResult<Approval>? {
        val record = record(nodeId) ?: return null
        val result = gateway.approve(record, order, signer)
        if (result.isAccepted) return result.also { settle(record, order) }
        refresh(nodeId)
        return result
    }

    suspend fun closeOwnAccess(nodeId: String, appId: String): Boolean {
        val key = SessionKey(nodeId, appId)
        closing.update { it + key }
        quiet.begin(nodeId)
        sessions.end(key)
        refresh(nodeId)
        return key !in closing.value
    }

    suspend fun closeAllOwnAccess(): Boolean = coroutineScope {
        sessions.state.value.keys.map { async { closeOwnAccess(it.nodeId, it.appId) } }.awaitAll().all { it }
    }

    suspend fun lock(nodeId: String): HubResult<Unit>? {
        quiet.begin(nodeId)
        sessions.endNode(nodeId)
        return inTurn(nodeId) {
            record(nodeId)?.let { gateway.lock(it) }.also { read(nodeId) }
        }
    }

    suspend fun lockAll(): List<String> = coroutineScope {
        records().map { record -> async { record.name.takeUnless { lock(record.id) is HubResult.Success } } }
            .awaitAll()
            .filterNotNull()
    }

    fun restartConnector(nodeId: String, appId: String) {
        record(nodeId)?.let { sessions.restart(it, appId) }
    }

    suspend fun forget(nodeId: String): Boolean {
        val record = record(nodeId) ?: return true
        sessions.endNode(nodeId)
        if (!store.remove(nodeId)) return false
        withContext(io) { record.aliases.forEach(keys::delete) }
        live.update { it - nodeId }
        return true
    }

    private suspend fun settle(record: NodeRecord, order: GrantOrder) {
        val isOwn = order.targetClientId == record.clientId
        if (isOwn) closing.update { it - SessionKey(record.id, order.appId) }
        if (isOwn && order.action == GrantAction.GRANT_ACTION_CLOSE) quiet.begin(record.id)
        if (isOwn && order.action == GrantAction.GRANT_ACTION_REVOKE_CLIENT) forget(record.id) else refresh(record.id)
    }

    private suspend fun <T> inTurn(nodeId: String, block: suspend () -> T): T =
        scope.async { turns.getOrPut(nodeId, ::Mutex).withLock { block() } }.await()

    private suspend fun read(nodeId: String) {
        val record = record(nodeId) ?: return
        change(nodeId) { copy(isRefreshing = true) }
        val approvalKey = withContext(io) { keys.approvalState(record.approvalAlias) }
        change(nodeId) { copy(approvalKey = approvalKey) }
        closing.value.filter { it.nodeId == nodeId }.forEach { finishClosing(record, it) }
        applyReading(record, gateway.read(record))
    }

    private suspend fun finishClosing(record: NodeRecord, key: SessionKey) {
        val result = gateway.closeOwnGrant(record, key.appId)
        val isGone = result is HubResult.Denied && result.code in NOTHING_TO_CLOSE
        if (isGone || result is HubResult.Success) closing.update { it - key }
    }

    private suspend fun applyReading(record: NodeRecord, result: HubResult<NodeReading>) {
        change(record.id) { copy(isRefreshing = false, problem = result.problemOrNull()) }
        val reading = (result as? HubResult.Success)?.value ?: return
        change(record.id) { copy(reading = reading) }
        val updated = updated(record, reading)
        if (updated != record) store.change(record.id) { updated(it, reading) }
        sessions.follow(updated, reading.grants.filter { it.clientId == record.clientId && !isClosing(record, it) })
    }

    private fun isClosing(record: NodeRecord, grant: NodeGrant): Boolean =
        SessionKey(record.id, grant.appId) in closing.value

    private fun updated(record: NodeRecord, reading: NodeReading): NodeRecord {
        val now = clock.wallMillis()
        val isSeenRecently = now - record.seenAtMillis in 0..SEEN_STEP_MILLIS
        return record.copy(
            name = reading.name.ifEmpty { record.name },
            ports = LoopbackPlan.ports(record.ports, reading.apps.map { it.id }),
            seenAtMillis = if (isSeenRecently) record.seenAtMillis else now,
        )
    }

    private fun snapshots(records: List<NodeRecord>?, live: Map<String, NodeLive>): List<NodeSnapshot>? =
        records?.map { NodeSnapshot(it, live[it.id] ?: NodeLive()) }?.sortedBy { it.name.lowercase() }

    private fun change(nodeId: String, change: NodeLive.() -> NodeLive) =
        live.update { it + (nodeId to (it[nodeId] ?: NodeLive()).change()) }

    private fun records(): List<NodeRecord> = store.records.value.orEmpty()

    private fun record(nodeId: String): NodeRecord? = records().firstOrNull { it.id == nodeId }

    private companion object {
        val NOTHING_TO_CLOSE = setOf(
            DenyCode.DENY_CODE_NO_GRANT,
            DenyCode.DENY_CODE_LOCKED,
            DenyCode.DENY_CODE_NOT_ENROLLED,
        )
        val SEEN_STEP_MILLIS = 5.minutes.inWholeMilliseconds
    }
}
