package dev.proflyder.home.feature.nodes

import agenthub.proto.channel.v1.ClientFrame
import agenthub.proto.channel.v1.GuardFrame
import android.content.Intent
import dev.proflyder.home.core.devicekey.DeviceSignatureFailure
import dev.proflyder.home.core.devicekey.SigningKey
import dev.proflyder.home.core.hub.AppStream
import dev.proflyder.home.core.hub.ChannelIdentity
import dev.proflyder.home.core.hub.HubChannel
import dev.proflyder.home.core.hub.HubConnections
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubNode
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.feature.nodes.connector.StockAppState
import dev.proflyder.home.feature.nodes.connector.StockApps
import dev.proflyder.home.feature.nodes.data.NodeStore
import dev.proflyder.home.feature.nodes.data.StoredNodes
import dev.proflyder.home.feature.nodes.hub.Approval
import dev.proflyder.home.feature.nodes.hub.ApprovalSigner
import dev.proflyder.home.feature.nodes.hub.NodeGateway
import dev.proflyder.home.feature.nodes.identity.ApprovalKeyState
import dev.proflyder.home.feature.nodes.identity.CreatedKey
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import dev.proflyder.home.feature.nodes.identity.PhoneSupport
import dev.proflyder.home.feature.nodes.model.GrantOrder
import dev.proflyder.home.feature.nodes.model.HistorySlice
import dev.proflyder.home.feature.nodes.model.LoopbackPlan
import dev.proflyder.home.feature.nodes.model.NodeClient
import dev.proflyder.home.feature.nodes.model.NodeReading
import dev.proflyder.home.feature.nodes.model.NodeRecord
import dev.proflyder.home.feature.vpn.VpnHold
import dev.proflyder.home.feature.vpn.VpnHoldState
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.time.Duration
import kotlinx.coroutines.flow.MutableStateFlow

internal class FakeHub(@Volatile var serve: suspend (ClientFrame) -> HubResult<GuardFrame>) : HubConnections {
    val requests = CopyOnWriteArrayList<ClientFrame>()
    val nodes = CopyOnWriteArrayList<HubNode>()
    val timeouts = CopyOnWriteArrayList<Duration>()
    val exporter = ByteArray(32) { 7 }
    var app: suspend () -> HubResult<AppStream> = { HubResult.Failed(HubFailure.INTERNAL) }
    var failure: HubFailure? = null

    private val channel = object : HubChannel {
        override val exporter: ByteArray get() = this@FakeHub.exporter
        override val nodeKeySpki: ByteArray = NodeFixtures.nodeKey()

        override suspend fun request(timeout: Duration, fill: ClientFrame.Builder.() -> Unit): HubResult<GuardFrame> {
            val frame = ClientFrame.newBuilder().apply(fill).build()
            requests += frame
            timeouts += timeout
            return serve(frame)
        }
    }

    override suspend fun <T> useChannel(
        node: HubNode,
        identity: ChannelIdentity,
        block: suspend (HubChannel) -> HubResult<T>,
    ): HubResult<T> {
        nodes += node
        return failure?.let { HubResult.Failed(it) } ?: block(channel)
    }

    override suspend fun openApp(node: HubNode, identity: ChannelIdentity, appId: String): HubResult<AppStream> = app()
}

internal fun guard(fill: GuardFrame.Builder.() -> Unit): HubResult<GuardFrame> =
    HubResult.Success(GuardFrame.newBuilder().setVersion(1).setRequestId(1).apply(fill).build())

internal class FakeNodeKeys : NodeKeys {
    val deleted = CopyOnWriteArrayList<String>()
    val sweeps = CopyOnWriteArrayList<Set<String>>()
    val challenges = CopyOnWriteArrayList<ByteArray>()
    val lostChannels: MutableSet<String> = ConcurrentHashMap.newKeySet()
    var phone = PhoneSupport.READY
    var state = ApprovalKeyState.READY
    var signing: SigningKey = SigningKey.Failed(DeviceSignatureFailure.KEY_MISSING)
    var createsChannel = true
    var createsApproval = true
    private var created = 0

    override fun support(): PhoneSupport = phone

    override fun createChannelKey(attestationChallenge: ByteArray): CreatedKey? {
        challenges += attestationChallenge
        if (!createsChannel) return null
        return CreatedKey("nodes.channel.new", NodeFixtures.identity.publicKeySpki, listOf(byteArrayOf(1)))
    }

    override fun createApprovalKey(attestationChallenge: ByteArray): CreatedKey? {
        challenges += attestationChallenge
        if (!createsApproval) return null
        created += 1
        return CreatedKey("nodes.approval.new$created", byteArrayOf(4, 5, 6), listOf(byteArrayOf(2)))
    }

    override fun channel(alias: String): ChannelIdentity? = NodeFixtures.identity.takeIf { alias !in lostChannels }

    override fun approvalState(alias: String): ApprovalKeyState = state

    override fun approvalSignature(alias: String): SigningKey = signing

    override fun delete(alias: String) {
        deleted += alias
    }

    override fun deleteAllExcept(aliases: Set<String>) {
        sweeps += aliases
    }
}

internal class FakeNodeStore(vararg initial: NodeRecord) : NodeStore {
    override val records = MutableStateFlow<List<NodeRecord>?>(initial.toList())
    var saves = true
    var reads = true
    private var nextHost = 0

    override suspend fun stored(): StoredNodes? {
        val saved = records.value.orEmpty()
        return StoredNodes(saved, LoopbackPlan.nextHost(nextHost, saved)).takeIf { reads }
    }

    override suspend fun put(record: NodeRecord): Boolean = save { old -> old.filterNot { it.id == record.id } + record }

    override suspend fun change(nodeId: String, change: (NodeRecord) -> NodeRecord): Boolean =
        save { old -> old.map { if (it.id == nodeId) change(it) else it } }

    override suspend fun remove(nodeId: String): Boolean = save { old -> old.filterNot { it.id == nodeId } }

    private fun save(change: (List<NodeRecord>) -> List<NodeRecord>): Boolean {
        if (!saves) return false
        nextHost = LoopbackPlan.nextHost(nextHost, records.value.orEmpty())
        records.value = change(records.value.orEmpty())
        return true
    }
}

internal class FakeNodeGateway : NodeGateway {
    val calls = CopyOnWriteArrayList<String>()
    val orders = CopyOnWriteArrayList<GrantOrder>()
    var reading: HubResult<NodeReading> = HubResult.Success(NodeFixtures.reading())
    var clients: HubResult<List<NodeClient>> = HubResult.Success(emptyList())
    var pages: (Long) -> HubResult<HistorySlice> = { HubResult.Success(HistorySlice(emptyList(), 0)) }
    var closing: HubResult<Unit> = HubResult.Success(Unit)
    var locking: (NodeRecord) -> HubResult<Unit> = { HubResult.Success(Unit) }
    var approving: suspend (NodeRecord, GrantOrder, ApprovalSigner) -> HubResult<Approval> =
        { _, _, _ -> HubResult.Success(Approval.Accepted(null)) }

    override suspend fun read(record: NodeRecord): HubResult<NodeReading> {
        calls += "read"
        return reading
    }

    override suspend fun clients(record: NodeRecord): HubResult<List<NodeClient>> {
        calls += "clients"
        return clients
    }

    override suspend fun history(record: NodeRecord, before: Long): HubResult<HistorySlice> {
        calls += "history $before"
        return pages(before)
    }

    override suspend fun approve(record: NodeRecord, order: GrantOrder, signer: ApprovalSigner): HubResult<Approval> {
        orders += order
        return approving(record, order, signer)
    }

    override suspend fun closeOwnGrant(record: NodeRecord, appId: String): HubResult<Unit> {
        calls += "close $appId"
        return closing
    }

    override suspend fun lock(record: NodeRecord): HubResult<Unit> {
        calls += "lock ${record.name}"
        return locking(record)
    }
}

internal class FakeStockApps(var phoneApp: StockAppState = StockAppState.READY) : StockApps {
    override fun state(appId: String): StockAppState = phoneApp

    override fun isOwner(appId: String, uid: Int): Boolean = phoneApp == StockAppState.READY && uid == APP_UID

    override fun launchIntent(appId: String): Intent? = Intent("launch.$appId")

    companion object {
        const val APP_UID = 10_123
    }
}

internal class FakeVpnHold : VpnHold {
    override val state = MutableStateFlow(VpnHoldState.RELEASED)
    val calls = CopyOnWriteArrayList<String>()
    var acquired = VpnHoldState.COVERED

    override fun acquire() {
        calls += "acquire"
        state.value = acquired
    }

    override fun release() {
        calls += "release"
        state.value = VpnHoldState.RELEASED
    }
}
