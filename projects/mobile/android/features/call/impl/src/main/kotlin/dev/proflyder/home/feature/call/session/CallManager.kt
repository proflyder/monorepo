package dev.proflyder.home.feature.call.session

import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.model.IntercomCall
import dev.proflyder.home.core.model.IntercomCallState
import dev.proflyder.home.core.model.IntercomEndReason
import dev.proflyder.home.core.model.IntercomEndpoint
import dev.proflyder.home.core.model.IntercomEndpointKind
import dev.proflyder.home.core.model.IntercomOutgoingSignal
import dev.proflyder.home.core.model.IntercomSdpSignal
import dev.proflyder.home.core.model.IntercomSdpType
import dev.proflyder.home.core.model.IntercomWatchEvent
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.network.IntercomClient
import dev.proflyder.home.feature.call.CallController
import dev.proflyder.home.feature.call.CallFailure
import dev.proflyder.home.feature.call.CallPhase
import dev.proflyder.home.feature.call.CallSnapshot
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

@SingleIn(AppScope::class)
@Inject
internal class CallManager(
    private val client: IntercomClient,
    private val mediaFactory: CallMediaFactory,
    private val scope: CoroutineScope,
    private val clock: Clock,
    private val settings: CallSessionSettings,
) : CallController {

    private val mutableState = MutableStateFlow(CallSnapshot())
    override val state: StateFlow<CallSnapshot> = mutableState.asStateFlow()

    private val ownership = Any()
    private var current: CallSession? = null
    private var latest: CallSession? = null
    @Volatile
    private var selfEndpointId: String? = null

    override fun placeCall() {
        val session = beginSession() ?: return
        session.launch { client.watch().collect { event -> onWatchEvent(session, event) } }
        session.launch { session.exclusive { media -> dial(session, media) } }
    }

    private fun beginSession(): CallSession? = synchronized(ownership) {
        if (current != null) return null
        mutableState.value = CallSnapshot(phase = CallPhase.DIALING, peerName = settings.peerFallbackName)
        CallSession(scope, latest?.job).also {
            current = it
            latest = it
        }
    }

    override fun hangup() {
        val session = synchronized(ownership) { current } ?: return
        val phase = state.value.phase
        val wasRinging = phase == CallPhase.DIALING || phase == CallPhase.RINGING
        finish(session, if (wasRinging) IntercomEndReason.CANCELED else IntercomEndReason.HANGUP, failure = null)
    }

    override fun reportPermissionDenied() = synchronized(ownership) {
        if (current == null) mutableState.value = CallSnapshot(phase = CallPhase.ENDED, failure = CallFailure.PermissionDenied)
    }

    override fun setMuted(muted: Boolean) {
        mutableState.update { it.copy(muted = muted) }
        val session = synchronized(ownership) { current } ?: return
        session.launch { session.exclusive { media -> media.setMuted(state.value.muted) } }
    }

    override fun dismissEnded() {
        mutableState.update { if (it.phase == CallPhase.ENDED) CallSnapshot() else it }
    }

    private suspend fun dial(session: CallSession, media: CallMediaLink) {
        session.awaitPrevious()
        val station = findStation(session) ?: return
        updatePeer(session, station)
        val registration = client.registerEndpoint(SELF_NAME, SELF_CAPABILITIES)
        if (registration is Outcome.Success) selfEndpointId = registration.value.id
        if (!startCall(session, station.id)) return
        startWatchdog(session)
        connectMedia(session, media)
    }

    private suspend fun findStation(session: CallSession): IntercomEndpoint? {
        val station = when (val endpoints = client.listEndpoints()) {
            is Outcome.Failure -> {
                finish(session, IntercomEndReason.UNREACHABLE, endpoints.failure.toCallFailure(stationLookup = true))
                return null
            }
            is Outcome.Success -> endpoints.value.preferredStation()
        }
        if (station == null) finish(session, IntercomEndReason.UNREACHABLE, CallFailure.StationOffline)
        return station
    }

    private suspend fun startCall(session: CallSession, stationId: String): Boolean {
        currentCoroutineContext().ensureActive()
        return withContext(NonCancellable) { requestCall(session, stationId) }
    }

    private suspend fun requestCall(session: CallSession, stationId: String): Boolean {
        val started = when (val result = client.startCall(stationId, settings.newIdempotencyKey())) {
            is Outcome.Failure -> {
                finish(session, result.failure.toEndReason(), result.failure.toCallFailure())
                return false
            }
            is Outcome.Success -> result.value
        }
        if (started.state == IntercomCallState.ENDED) {
            finish(session, started.endReason, failure = null, alreadyEnded = true)
            return false
        }
        val accepted = publish(session) { it.copy(callId = started.id, phase = started.state.toPhase(CallPhase.RINGING)) }
        if (!accepted) client.hangup(started.id, IntercomEndReason.CANCELED)
        return accepted
    }

    private suspend fun connectMedia(session: CallSession, link: CallMediaLink) {
        val iceServers = (client.getIceConfig() as? Outcome.Success)?.value.orEmpty()
        val media = mediaFactory.create()
        if (link.open(media, iceServers, state.value.muted) is Outcome.Failure) {
            finish(session, IntercomEndReason.ERROR, CallFailure.MediaFailure)
            return
        }
        session.launch { media.events.collect { event -> onMediaEvent(session, event) } }
    }

    private suspend fun onMediaEvent(session: CallSession, event: CallMediaEvent) {
        when (event) {
            is CallMediaEvent.LocalCandidate -> sendSignal(IntercomOutgoingSignal.IceCandidate(event.candidate))
            CallMediaEvent.Failed -> finish(session, IntercomEndReason.ERROR, CallFailure.MediaFailure)
        }
    }

    private suspend fun onWatchEvent(session: CallSession, event: IntercomWatchEvent) = session.exclusive { media ->
        when (event) {
            is IntercomWatchEvent.CallChanged -> onCallChanged(session, media, event)
            is IntercomWatchEvent.Sdp -> onSdp(session, media, event)
            is IntercomWatchEvent.IceCandidate -> onRemoteCandidate(media, event)
            is IntercomWatchEvent.IceEnd -> Unit
        }
    }

    private suspend fun onCallChanged(session: CallSession, media: CallMediaLink, event: IntercomWatchEvent.CallChanged) {
        val call = event.call
        if (state.value.callId != call.id) {
            declineIfRingingSelf(event)
            return
        }
        call.callee?.let { updatePeer(session, it) }
        applyRemoteState(session, media, call)
    }

    private suspend fun declineIfRingingSelf(event: IntercomWatchEvent.CallChanged) {
        val call = event.call
        val self = selfEndpointId ?: return
        if (call.state == IntercomCallState.RINGING && call.callee?.id == self) {
            client.hangup(call.id, IntercomEndReason.DECLINED)
        }
    }

    private suspend fun applyRemoteState(session: CallSession, media: CallMediaLink, call: IntercomCall) {
        when (call.state) {
            IntercomCallState.RINGING -> updatePhase(session, CallPhase.RINGING)
            IntercomCallState.CONNECTING -> {
                updatePhase(session, CallPhase.CONNECTING)
                sendOfferOnce(session, media)
            }
            IntercomCallState.ACTIVE -> markActive(session)
            IntercomCallState.ENDED -> finish(session, call.endReason, failure = null, alreadyEnded = true)
            IntercomCallState.UNSPECIFIED -> Unit
        }
    }

    private fun markActive(session: CallSession) {
        val nowUnix = clock.wallMillis() / MILLIS_PER_SECOND
        publish(session) {
            it.copy(phase = CallPhase.ACTIVE, activeSinceUnix = it.activeSinceUnix.takeIf { since -> since > 0 } ?: nowUnix)
        }
    }

    private suspend fun onSdp(session: CallSession, media: CallMediaLink, event: IntercomWatchEvent.Sdp) {
        if (state.value.callId != event.callId) return
        if (event.signal.type != IntercomSdpType.ANSWER) return
        when (media.applyAnswer(event.signal.sdp)) {
            null -> Unit
            is Outcome.Failure -> finish(session, IntercomEndReason.ERROR, CallFailure.MediaFailure)
            is Outcome.Success -> updatePhase(session, CallPhase.CONNECTING)
        }
    }

    private suspend fun onRemoteCandidate(media: CallMediaLink, event: IntercomWatchEvent.IceCandidate) {
        if (state.value.callId != event.callId) return
        media.addCandidate(event.candidate)
    }

    private suspend fun sendOfferOnce(session: CallSession, media: CallMediaLink) {
        when (val offer = media.createOfferOnce()) {
            null -> Unit
            is Outcome.Success -> sendSignal(IntercomOutgoingSignal.Sdp(IntercomSdpSignal(IntercomSdpType.OFFER, offer.value)))
            is Outcome.Failure -> finish(session, IntercomEndReason.ERROR, CallFailure.MediaFailure)
        }
    }

    private suspend fun sendSignal(signal: IntercomOutgoingSignal) {
        val id = state.value.callId ?: return
        client.sendSignal(id, signal)
    }

    private fun updatePeer(session: CallSession, endpoint: IntercomEndpoint) {
        if (endpoint.displayName.isBlank()) return
        publish(session) { if (it.peerName.isBlank()) it.copy(peerName = endpoint.displayName) else it }
    }

    private fun updatePhase(session: CallSession, phase: CallPhase) {
        publish(session) { it.copy(phase = phase) }
    }

    private fun publish(session: CallSession, change: (CallSnapshot) -> CallSnapshot): Boolean = synchronized(ownership) {
        val owned = current === session
        if (owned) mutableState.update(change)
        owned
    }

    private fun startWatchdog(session: CallSession) {
        session.launch {
            val answered = withTimeoutOrNull(settings.watchdog) { state.first { it.phase == CallPhase.ACTIVE } }
            if (answered == null) finish(session, IntercomEndReason.TIMEOUT, CallFailure.Timeout)
        }
    }

    private fun finish(
        session: CallSession,
        reason: IntercomEndReason,
        failure: CallFailure?,
        alreadyEnded: Boolean = false,
    ) {
        val last = release(session, reason, failure) ?: return
        session.close()
        val id = last.callId ?: return
        if (!alreadyEnded) scope.launch { client.hangup(id, reason.reported()) }
    }

    private fun release(session: CallSession, reason: IntercomEndReason, failure: CallFailure?): CallSnapshot? =
        synchronized(ownership) {
            if (current !== session) return null
            current = null
            mutableState.getAndUpdate { it.copy(phase = CallPhase.ENDED, endReason = reason, failure = failure) }
        }

    private companion object {
        const val MILLIS_PER_SECOND = 1_000L
        const val SELF_NAME = "Phone"
        val SELF_CAPABILITIES = listOf("audio")
    }
}

internal fun List<IntercomEndpoint>.preferredStation(): IntercomEndpoint? =
    firstOrNull { it.kind == IntercomEndpointKind.STATION && it.online }
        ?: firstOrNull { it.kind == IntercomEndpointKind.STATION }

internal fun IntercomEndReason.reported(): IntercomEndReason = when (this) {
    IntercomEndReason.CANCELED, IntercomEndReason.DECLINED -> this
    else -> IntercomEndReason.HANGUP
}

internal fun IntercomCallState.toPhase(fallback: CallPhase): CallPhase = when (this) {
    IntercomCallState.RINGING -> CallPhase.RINGING
    IntercomCallState.CONNECTING -> CallPhase.CONNECTING
    IntercomCallState.ACTIVE -> CallPhase.ACTIVE
    IntercomCallState.ENDED -> CallPhase.ENDED
    IntercomCallState.UNSPECIFIED -> fallback
}
