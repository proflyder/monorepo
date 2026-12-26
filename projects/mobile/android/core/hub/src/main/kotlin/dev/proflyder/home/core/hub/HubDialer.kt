package dev.proflyder.home.core.hub

import java.io.Closeable
import java.net.Socket
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

interface HubConnections {
    suspend fun <T> useChannel(
        node: HubNode,
        identity: ChannelIdentity,
        block: suspend (HubChannel) -> HubResult<T>,
    ): HubResult<T>

    suspend fun openApp(node: HubNode, identity: ChannelIdentity, appId: String): HubResult<AppStream>
}

class HubDialer(
    platform: TlsPlatform,
    private val dispatcher: CoroutineDispatcher,
    private val timeout: Duration = 6.seconds,
    private val liveness: SocketLiveness = SocketLiveness { it.keepAlive = true },
    private val newSocket: () -> Socket = ::Socket,
) : HubConnections {
    private val handshake = ChannelHandshake(platform)

    override suspend fun <T> useChannel(
        node: HubNode,
        identity: ChannelIdentity,
        block: suspend (HubChannel) -> HubResult<T>,
    ): HubResult<T> = withContext(dispatcher) {
        dial(node, identity).then { stream -> FramedHubChannel(stream).use { block(it) } }
    }

    override suspend fun openApp(node: HubNode, identity: ChannelIdentity, appId: String): HubResult<AppStream> =
        dial(node, identity).then { stream -> AppStream.over(FramedHubChannel(stream), appId) }

    private suspend fun dial(node: HubNode, identity: ChannelIdentity): HubResult<SecureStream> {
        val raw = newSocket()
        val stream = withTimeoutOrNull(timeout) {
            closingOnCancel(raw) { runCatching { connect(raw, node, identity) } }
        } ?: return HubResult.Failed(HubFailure.TIMED_OUT)
        return stream.fold(
            onSuccess = { HubResult.Success(it) },
            onFailure = { refused(raw, it) },
        )
    }

    private fun connect(raw: Socket, node: HubNode, identity: ChannelIdentity): SecureStream {
        raw.tcpNoDelay = true
        liveness.watch(raw)
        raw.connect(node.relay.resolve(), timeout.inWholeMilliseconds.toInt())
        return handshake.over(raw, node, identity)
    }

    private fun refused(raw: Closeable, error: Throwable): HubResult<Nothing> {
        runCatching(raw::close)
        return HubResult.Failed(failureOf(error))
    }
}
