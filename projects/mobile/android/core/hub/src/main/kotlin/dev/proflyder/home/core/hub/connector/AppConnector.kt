package dev.proflyder.home.core.hub.connector

import dev.proflyder.home.core.hub.AppStream
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.hub.closingOnCancel
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.withContext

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
        !isExpectedApp(client) -> RefusedConnection.NOT_THE_APP
        !permits.tryAcquire() -> RefusedConnection.TOO_MANY
        else -> null
    }

    private fun isExpectedApp(client: Socket): Boolean = runCatching {
        val remote = client.remoteSocketAddress as InetSocketAddress
        val local = client.localSocketAddress as InetSocketAddress
        ownerCheck.isExpectedApp(remote, local)
    }.getOrDefault(false)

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
        val stream = openWithRedial() ?: return reset(client)
        events.onOpened(stream.remainingSeconds)
        stream.use { BytePump(client, it).run() }
    }

    private suspend fun openWithRedial(): AppStream? {
        var failure = HubFailure.UNREACHABLE
        for (pause in policy.redialDelays + null) {
            when (val opened = openApp()) {
                is HubResult.Success -> return opened.value
                is HubResult.Denied -> return denied(opened)
                is HubResult.Failed -> failure = opened.reason
            }
            if (pause == null || failure !in TRANSIENT) break
            delay(pause)
        }
        events.onUnreachable(failure)
        return null
    }

    private fun denied(answer: HubResult.Denied): AppStream? {
        events.onDenied(answer.code)
        return null
    }

    private companion object {
        val TRANSIENT = setOf(HubFailure.UNREACHABLE, HubFailure.TIMED_OUT, HubFailure.CLOSED)
    }
}
