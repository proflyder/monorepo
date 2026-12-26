package dev.proflyder.home.core.hub.connector

import agenthub.proto.channel.v1.DenyCode
import dev.proflyder.home.core.hub.AppStream
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.hub.closingOnCancel
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.mapLatest
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

enum class ConnectorEnd {
    ADDRESS_TAKEN,
    LISTENER_LOST,
}

class AppConnector(
    private val address: InetSocketAddress,
    private val ownerCheck: OwnerCheck,
    private val events: ConnectorEvents,
    private val dispatcher: CoroutineDispatcher,
    private val policy: ConnectorPolicy = ConnectorPolicy(),
    private val paths: StateFlow<RelayPath> = MutableStateFlow(RelayPath.DIRECT),
    private val hasAccess: () -> Boolean = { true },
    private val openApp: suspend () -> HubResult<AppStream>,
) {
    private val permits = Semaphore(policy.maxConnections)
    private val live = ConcurrentHashMap.newKeySet<Job>()

    init {
        require(address.address?.isLoopbackAddress == true) { "The connector listens on loopback only" }
    }

    fun endConnections() = live.forEach { it.cancel() }

    suspend fun run(): ConnectorEnd = withContext(dispatcher) {
        ServerSocket().use { server -> bindAndServe(server) }
    }

    private suspend fun bindAndServe(server: ServerSocket): ConnectorEnd {
        val bound = runCatching {
            server.reuseAddress = true
            server.bind(address, policy.backlog)
        }
        if (bound.isFailure) return ConnectorEnd.ADDRESS_TAKEN
        events.onListening()
        coroutineScope { accept(server) }
        return ConnectorEnd.LISTENER_LOST
    }

    private suspend fun CoroutineScope.accept(server: ServerSocket) {
        while (isActive) {
            val client = closingOnCancel(server) { runCatching(server::accept).getOrNull() } ?: return
            admit(client)
        }
    }

    private fun CoroutineScope.admit(client: Socket) {
        val refusal = refusalOf(client)
        if (refusal == null) {
            return serve(client)
        }
        events.onRefused(refusal)
        reset(client)
    }

    private fun CoroutineScope.serve(client: Socket) {
        val connection = launch(start = CoroutineStart.LAZY) { relay(client) }
        live += connection
        connection.invokeOnCompletion {
            live -= connection
            release(client)
        }
        connection.start()
    }

    private fun refusalOf(client: Socket): RefusedConnection? = when {
        !hasAccess() -> RefusedConnection.NO_ACCESS
        ownerOf(client) == ConnectionOwner.OTHER_APP -> RefusedConnection.NOT_THE_APP
        !permits.tryAcquire() -> RefusedConnection.TOO_MANY
        else -> null
    }

    private fun ownerOf(client: Socket): ConnectionOwner = runCatching {
        val remote = client.remoteSocketAddress as InetSocketAddress
        val local = client.localSocketAddress as InetSocketAddress
        ownerCheck.ownerOf(remote, local)
    }.getOrDefault(ConnectionOwner.OTHER_APP)

    private fun release(client: Socket) {
        runCatching { client.close() }
        permits.release()
    }

    private fun reset(client: Socket) {
        runCatching { client.setSoLinger(true, 0) }
        runCatching { client.close() }
    }

    private suspend fun relay(client: Socket) {
        if (!hasAccess()) return reset(client)
        val route = openWhileHeld() ?: return reset(client)
        events.onOpened(route.stream.remainingSeconds)
        route.stream.use { pump(client, route) }
    }

    private suspend fun pump(client: Socket, route: OpenRoute) = coroutineScope {
        val transfer = launch { BytePump(client, route.stream).run() }
        val otherPath = launch { paths.first { it != route.path } }
        select {
            transfer.onJoin { otherPath.cancel() }
            otherPath.onJoin { transfer.cancel() }
        }
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    private suspend fun openWhileHeld(): OpenRoute? {
        val failures = AtomicReference(HubFailure.TIMED_OUT)
        val answer = withTimeoutOrNull(policy.holdLimit) { paths.mapLatest { dialOver(it, failures::set) }.first() }
        return when (answer) {
            is DialAnswer.Opened -> answer.route
            is DialAnswer.Refused -> noRoute { events.onDenied(answer.code) }
            is DialAnswer.Broken, null -> noRoute { events.onUnreachable(failures.get()) }
        }
    }

    private fun noRoute(report: () -> Unit): OpenRoute? {
        report()
        return null
    }

    private suspend fun dialOver(path: RelayPath, onFailure: (HubFailure) -> Unit): DialAnswer {
        while (true) {
            val answer = answerOf(openApp(), path, onFailure)
            if (answer != null) return answer
            delay(policy.redialPause)
        }
    }

    private fun answerOf(result: HubResult<AppStream>, path: RelayPath, onFailure: (HubFailure) -> Unit): DialAnswer? = when (result) {
        is HubResult.Success -> DialAnswer.Opened(OpenRoute(result.value, path))
        is HubResult.Denied -> DialAnswer.Refused(result.code)
        is HubResult.Failed -> {
            onFailure(result.reason)
            DialAnswer.Broken.takeIf { result.reason !in TRANSIENT }
        }
    }

    private class OpenRoute(val stream: AppStream, val path: RelayPath)

    private sealed interface DialAnswer {
        class Opened(val route: OpenRoute) : DialAnswer

        class Refused(val code: DenyCode) : DialAnswer

        data object Broken : DialAnswer
    }

    private companion object {
        val TRANSIENT = setOf(HubFailure.UNREACHABLE, HubFailure.TIMED_OUT, HubFailure.CLOSED, HubFailure.NODE_OFFLINE)
    }
}
