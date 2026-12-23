package dev.proflyder.home.feature.call.session

import dev.proflyder.home.core.model.IntercomIceCandidate
import dev.proflyder.home.core.model.IntercomIceServer
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure

internal class CallMediaLink {
    private var media: CallMedia? = null
    private var offerSent = false
    private var closed = false

    suspend fun open(created: CallMedia, iceServers: List<IntercomIceServer>, muted: Boolean): Outcome<Unit> {
        media = created
        if (closed) {
            close()
            return Outcome.Failure(RemoteFailure.ProtocolFailure("the call is over"))
        }
        val prepared = created.prepare(iceServers)
        created.setMuted(muted)
        return prepared
    }

    suspend fun createOfferOnce(): Outcome<String>? {
        if (offerSent) return null
        offerSent = true
        return media?.createOffer()
    }

    suspend fun applyAnswer(sdp: String): Outcome<Unit>? = media?.setRemoteAnswer(sdp)

    suspend fun addCandidate(candidate: IntercomIceCandidate) {
        media?.addRemoteCandidate(candidate)
    }

    fun setMuted(muted: Boolean) {
        media?.setMuted(muted)
    }

    fun close() {
        closed = true
        media?.close()
        media = null
    }
}
