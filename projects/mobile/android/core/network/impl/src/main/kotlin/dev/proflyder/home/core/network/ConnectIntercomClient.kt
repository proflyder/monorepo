package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.ConnectCode
import dev.proflyder.home.core.model.IntercomCall
import dev.proflyder.home.core.model.IntercomCallState
import dev.proflyder.home.core.model.IntercomEndReason
import dev.proflyder.home.core.model.IntercomEndpoint
import dev.proflyder.home.core.model.IntercomIceServer
import dev.proflyder.home.core.model.IntercomOutgoingSignal
import dev.proflyder.home.core.model.IntercomStatus
import dev.proflyder.home.core.model.IntercomWatchEvent
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.isAmbiguousRetryable
import dev.proflyder.home.core.runtime.Backoff
import dev.proflyder.home.core.runtime.reconnecting
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import java.io.IOException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.onStart
import kotlinx.serialization.SerializationException
import okio.BufferedSource

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class ConnectIntercomClient(private val http: HomeHttp) : IntercomClient {
    private val api: IntercomApi by lazy { http.rest(IntercomApi::class, Target.Intercom) }
    private val lastCall = LastCall { id -> api.getCall(CallRequestDto(id)).mapResult { it.call.toDomain() } }

    override suspend fun registerEndpoint(
        displayName: String,
        capabilities: List<String>,
    ): Outcome<IntercomEndpoint> = api.registerEndpoint(IntercomJson.registerEndpointRequest(displayName, capabilities))
        .mapResult { it.endpoint.toDomain() }

    override suspend fun listEndpoints(): Outcome<List<IntercomEndpoint>> =
        api.listEndpoints(EmptyBody).mapResult { it.endpoints.map(EndpointDto::toDomain) }

    override suspend fun startCall(calleeEndpointId: String, idempotencyKey: String): Outcome<IntercomCall> =
        api.startCall(IntercomJson.startCallRequest(calleeEndpointId, idempotencyKey)).mapResult { it.call.toDomain() }.also(lastCall::remember)

    override suspend fun answer(callId: String): Outcome<IntercomCall> =
        api.answer(CallRequestDto(callId)).mapResult { it.call.toDomain() }.also(lastCall::remember)

    override suspend fun hangup(callId: String, reason: IntercomEndReason): Outcome<IntercomCall> =
        api.hangup(IntercomJson.hangupRequest(callId, reason)).mapResult { it.call.toDomain() }.also(lastCall::remember)

    override suspend fun sendSignal(callId: String, signal: IntercomOutgoingSignal): Outcome<Boolean> =
        api.sendSignal(IntercomJson.sendSignalRequest(callId, signal)).mapResult { it.delivered }

    override suspend fun getIceConfig(): Outcome<List<IntercomIceServer>> =
        api.getIceConfig(EmptyBody).mapResult { response -> response.iceServers.map(IceServerDto::toDomain) }

    override suspend fun getStatus(): Outcome<IntercomStatus> =
        api.getStatus(EmptyBody).mapResult { it.toDomain() }

    override fun watch(): Flow<IntercomWatchEvent> =
        http.stream(Target.Intercom, watchRequest, ConnectWatchDecoder(lastCall))
            .reconnecting(WATCH_BACKOFF, ::isTemporary)
            .catch { if (it !is StreamUnauthorizedException) throw it }
            .onStart { lastCall.forget() }

    private fun isTemporary(failure: Throwable): Boolean =
        failure !is StreamUnauthorizedException && (failure is IOException || failure is SerializationException)

    private val watchRequest = StreamRequest(
        path = "home.v1.IntercomService/Watch",
        accept = CONNECT_STREAM_MEDIA_TYPE,
        body = ConnectFrames.encode(NetworkJson.encodeToString(EmptyBody.serializer(), EmptyBody)),
    )

    private companion object {
        const val CONNECT_STREAM_MEDIA_TYPE = "application/connect+json"
        val WATCH_BACKOFF = Backoff()
    }
}

internal class LastCall(private val read: suspend (String) -> Outcome<IntercomCall>) {
    private val live = MutableStateFlow<IntercomCall?>(null)

    fun remember(result: Outcome<IntercomCall>) {
        if (result is Outcome.Success) remember(result.value)
    }

    fun remember(call: IntercomCall) {
        live.value = call.takeIf { it.state != IntercomCallState.ENDED }
    }

    fun forget() {
        live.value = null
    }

    suspend fun missedChange(): IntercomWatchEvent? {
        val known = live.value ?: return null
        return when (val result = read(known.id)) {
            is Outcome.Failure -> null.also { result.failure.throwIfTemporary() }
            is Outcome.Success -> changeSince(known, result.value)
        }
    }

    private fun changeSince(known: IntercomCall, current: IntercomCall): IntercomWatchEvent? {
        if (current.state == known.state) return null
        remember(current)
        return IntercomWatchEvent.CallChanged(current, previousState = known.state)
    }

    private fun RemoteFailure.throwIfTemporary() {
        if (isAmbiguousRetryable()) throw RemoteFailureException(this)
    }
}

internal class ConnectWatchDecoder(private val lastCall: LastCall) : StreamDecoder<IntercomWatchEvent> {
    override suspend fun decode(source: BufferedSource, emit: suspend (IntercomWatchEvent) -> Unit) {
        lastCall.missedChange()?.let { emit(it) }
        generateSequence { ConnectFrames.read(source) }
            .onEach { if (it.endStream) it.throwIfFailed() }
            .takeWhile { !it.endStream }
            .mapNotNull { NetworkJson.decodeFromString(WatchEventDto.serializer(), it.payload).toDomain() }
            .forEach { deliver(it, emit) }
    }

    private suspend fun deliver(event: IntercomWatchEvent, emit: suspend (IntercomWatchEvent) -> Unit) {
        if (event is IntercomWatchEvent.CallChanged) lastCall.remember(event.call)
        emit(event)
    }

    private fun ConnectFrames.Frame.throwIfFailed() {
        val error = NetworkJson.decodeFromString(EndOfStreamDto.serializer(), payload.ifEmpty { "{}" }).error ?: return
        throw when (ConnectCode.fromWire(error.code)) {
            ConnectCode.UNAUTHENTICATED, ConnectCode.PERMISSION_DENIED -> StreamUnauthorizedException()
            else -> IOException("Connect stream ended: ${error.code}")
        }
    }
}

internal object ConnectFrames {
    private const val FLAG_END_STREAM = 0x02
    private const val MAX_FRAME_BYTES = 8 * 1024 * 1024

    data class Frame(val endStream: Boolean, val payload: String)

    fun encode(payload: String): ByteArray {
        val bytes = payload.toByteArray(Charsets.UTF_8)
        val out = ByteArray(5 + bytes.size)
        out[0] = 0
        out[1] = (bytes.size ushr 24).toByte()
        out[2] = (bytes.size ushr 16).toByte()
        out[3] = (bytes.size ushr 8).toByte()
        out[4] = bytes.size.toByte()
        bytes.copyInto(out, 5)
        return out
    }

    fun read(source: BufferedSource): Frame? {
        if (source.exhausted()) return null
        val header = source.readByteArray(5L)
        val flags = header[0].toInt() and 0xFF
        val length = ((header[1].toInt() and 0xFF) shl 24) or
            ((header[2].toInt() and 0xFF) shl 16) or
            ((header[3].toInt() and 0xFF) shl 8) or
            (header[4].toInt() and 0xFF)
        if (length < 0 || length > MAX_FRAME_BYTES) throw IOException("invalid Connect frame length")
        if (length == 0) return Frame(flags and FLAG_END_STREAM != 0, "")
        val payload = source.readByteArray(length.toLong()).toString(Charsets.UTF_8)
        return Frame(flags and FLAG_END_STREAM != 0, payload)
    }
}
