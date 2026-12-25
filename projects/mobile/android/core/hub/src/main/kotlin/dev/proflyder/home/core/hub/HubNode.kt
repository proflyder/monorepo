package dev.proflyder.home.core.hub

import agenthub.protocol.HubContract
import agenthub.protocol.KeyIds
import java.net.InetSocketAddress
import java.security.PrivateKey
import java.security.cert.X509Certificate

data class RelayAddress(val host: String, val port: Int) {
    fun resolve(): InetSocketAddress = InetSocketAddress(host, port)

    companion object {
        private val PORTS = 1..65535

        fun parse(text: String): RelayAddress? {
            val host = text.substringBeforeLast(':', "").removeSurrounding("[", "]")
            val port = text.substringAfterLast(':').toIntOrNull()?.takeIf { it in PORTS }
            val bracketed = text.startsWith("[")
            if (host.isEmpty() || port == null || (':' in host && !bracketed)) return null
            return RelayAddress(host, port)
        }
    }
}

class HubNode(val relay: RelayAddress, keySha256: ByteArray) {
    private val pin = keySha256.copyOf()
    val id: String = KeyIds.fromDigest(pin)
    val serverName: String = KeyIds.serverName(id)

    fun isKey(publicKeySpki: ByteArray): Boolean =
        pin.size == HubContract.DIGEST_BYTES && KeyIds.digest(publicKeySpki).contentEquals(pin)
}

class ChannelIdentity(val certificate: X509Certificate, val privateKey: PrivateKey) {
    val publicKeySpki: ByteArray get() = certificate.publicKey.encoded
}
