package dev.proflyder.home.core.hub

import agenthub.proto.channel.v1.ClientFrame
import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.GuardFrame
import agenthub.protocol.HubContract
import java.io.Closeable
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull

interface HubChannel {
    val exporter: ByteArray

    val nodeKeySpki: ByteArray

    suspend fun request(timeout: Duration = REPLY_TIMEOUT, fill: ClientFrame.Builder.() -> Unit): HubResult<GuardFrame>

    companion object {
        val REPLY_TIMEOUT: Duration = 10.seconds
    }
}

internal class FramedHubChannel(val stream: SecureStream) : HubChannel, Closeable by stream {
    private val frames = FrameStream(stream.input, stream.output)
    private val turn = Mutex()
    private var lastRequest = 0L

    override val exporter: ByteArray get() = stream.exporter.copyOf()

    override val nodeKeySpki: ByteArray get() = stream.nodeKeySpki.copyOf()

    override suspend fun request(timeout: Duration, fill: ClientFrame.Builder.() -> Unit): HubResult<GuardFrame> =
        turn.withLock { exchange(nextFrame(fill), timeout) }

    private fun nextFrame(fill: ClientFrame.Builder.() -> Unit): ClientFrame {
        lastRequest += 1
        return ClientFrame.newBuilder()
            .setVersions(HubContract.CHANNEL_VERSIONS)
            .setRequestId(lastRequest)
            .apply(fill)
            .build()
    }

    private suspend fun exchange(frame: ClientFrame, timeout: Duration): HubResult<GuardFrame> {
        val reply = withTimeoutOrNull(timeout) {
            closingOnCancel(stream::abort) { runCatching { roundTrip(frame) } }
        } ?: return HubResult.Failed(HubFailure.TIMED_OUT)
        return reply.fold(
            onSuccess = { checked(frame, it) },
            onFailure = { broken(replyFailure(it)) },
        )
    }

    private fun roundTrip(frame: ClientFrame): GuardFrame {
        frames.write(frame)
        return frames.read(GuardFrame.parser())
    }

    private fun checked(frame: ClientFrame, reply: GuardFrame): HubResult<GuardFrame> = when {
        reply.hasDenied() -> denied(frame, reply)
        reply.requestId != frame.requestId -> broken(HubFailure.PROTOCOL)
        reply.version !in versions -> broken(HubFailure.PROTOCOL)
        reply.responseCase == GuardFrame.ResponseCase.RESPONSE_NOT_SET -> broken(HubFailure.PROTOCOL)
        else -> HubResult.Success(reply)
    }

    private fun denied(frame: ClientFrame, reply: GuardFrame): HubResult<GuardFrame> {
        val answersThis = reply.requestId == frame.requestId || reply.requestId == 0L
        val code = reply.denied.code
        if (!answersThis || code == DenyCode.DENY_CODE_UNSPECIFIED) return broken(HubFailure.PROTOCOL)
        return HubResult.Denied(code, reply.denied.retryAfterS.coerceAtLeast(0))
    }

    private fun broken(reason: HubFailure): HubResult<Nothing> {
        stream.abort()
        return HubResult.Failed(reason)
    }

    private fun replyFailure(error: Throwable): HubFailure = when (val reason = failureOf(error)) {
        HubFailure.HANDSHAKE -> HubFailure.CLOSED
        else -> reason
    }

    private companion object {
        val versions = HubContract.CHANNEL_VERSIONS.run { min..max }
    }
}
