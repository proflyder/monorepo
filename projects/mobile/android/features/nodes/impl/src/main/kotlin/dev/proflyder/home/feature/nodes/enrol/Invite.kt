package dev.proflyder.home.feature.nodes.enrol

import agenthub.protocol.Enrolment
import dev.proflyder.home.core.hub.HubNode
import dev.proflyder.home.core.hub.RelayAddress
import dev.proflyder.home.feature.nodes.model.Hex

internal class Invite(
    val node: HubNode,
    val relay: String,
    val keySha256: String,
    val secret: ByteArray,
) {
    companion object {
        fun parse(text: String): Invite? {
            val invite = runCatching { Enrolment.parseInvite(text.filterNot(Char::isWhitespace)) }.getOrNull() ?: return null
            val address = RelayAddress.parse(invite.relayAddress) ?: return null
            val pin = invite.nodeKeySha256.toByteArray()
            return Invite(HubNode(address, pin), invite.relayAddress, Hex.encode(pin), invite.secret.toByteArray())
        }
    }
}
