package dev.proflyder.home.feature.nodes

import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.testing.FakeAppLogger
import dev.proflyder.home.core.testing.FakeClock
import dev.proflyder.home.feature.nodes.access.NodeBoard
import dev.proflyder.home.feature.nodes.connector.AccessSession
import dev.proflyder.home.feature.nodes.connector.AccessSessions
import dev.proflyder.home.feature.nodes.connector.ConnectionOwners
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.connector.StockAppDoor
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import dev.proflyder.home.feature.nodes.enrol.Enroller
import dev.proflyder.home.feature.nodes.enrol.EnrolmentRun
import dev.proflyder.home.feature.nodes.model.NodeRecord
import dev.proflyder.home.feature.nodes.presentation.NodeServices
import dev.proflyder.home.feature.nodes.tap.AccessQuiet
import dev.proflyder.home.feature.nodes.tap.AccessRequests
import java.net.InetAddress
import java.net.ServerSocket
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout

internal fun stopAndWait(scope: CoroutineScope) = runBlocking {
    withTimeout(NodesHarness.LIMIT) { scope.coroutineContext.job.cancelAndJoin() }
}

internal class NodesHarness(vararg records: NodeRecord) {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    val store = FakeNodeStore(*records)
    val gateway = FakeNodeGateway()
    val keys = FakeNodeKeys()
    val apps = FakeStockApps()
    val routes = FakeRelayRoutes()
    val clock = FakeClock(wallMillis = 1_766_600_000_000L)
    val logger = FakeAppLogger()
    val hub = FakeHub { HubResult.Failed(HubFailure.INTERNAL) }
    var owner: Int = FakeStockApps.APP_UID
    val sessions = AccessSessions(hub, keys, ConnectionOwners { _, _ -> owner }, apps, routes, clock, logger, scope, Dispatchers.IO)
    val enroller = Enroller(hub, keys, store, logger, Dispatchers.IO)
    val quiet = AccessQuiet(clock)
    val door = StockAppDoor(sessions, apps, routes)
    val board = NodeBoard(store, gateway, keys, sessions, enroller, quiet, clock, scope, Dispatchers.IO)
    val requests = AccessRequests(clock)
    val run = EnrolmentRun(enroller, scope)
    val services = NodeServices(board, sessions, apps, keys, routes, clock, requests, door)

    suspend fun session(key: SessionKey, isReached: (AccessSession?) -> Boolean): AccessSession? = withContext(Dispatchers.IO) {
        withTimeout(LIMIT) { sessions.state.first { isReached(it[key]) }[key] }
    }

    fun close() = stopAndWait(scope)

    companion object {
        val LIMIT = 10.seconds

        fun localRecord(): NodeRecord = NodeFixtures.record(ports = mapOf(T3_APP_ID to freePort())).copy(hostNumber = 1)

        private fun freePort(): Int = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { it.localPort }
    }
}
