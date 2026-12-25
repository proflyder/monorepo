package dev.proflyder.home.core.hub

import agenthub.protocol.ContractViolation
import agenthub.protocol.HubContract
import java.io.Closeable
import java.io.InputStream
import java.io.OutputStream
import java.net.Socket
import javax.net.ssl.SNIHostName
import javax.net.ssl.SSLParameters
import javax.net.ssl.SSLSocket

class SecureStream internal constructor(
    private val raw: Socket,
    private val tls: SSLSocket,
    val exporter: ByteArray,
    val nodeKeySpki: ByteArray,
) : Closeable {
    val input: InputStream = tls.inputStream
    val output: OutputStream = tls.outputStream

    fun abort() {
        runCatching { raw.close() }
    }

    override fun close() {
        runCatching { tls.close() }
        abort()
    }
}

internal class ChannelHandshake(private val platform: TlsPlatform) {
    fun over(raw: Socket, node: HubNode, identity: ChannelIdentity): SecureStream {
        val context = platform.newContext()
        context.init(arrayOf(ChannelKeyManager(identity)), arrayOf(NodeKeyTrust(node)), null)
        val tls = context.socketFactory.createSocket(raw, node.serverName, raw.port, true) as SSLSocket
        tls.useClientMode = true
        tls.sslParameters = parametersFor(tls.sslParameters, node)
        tls.startHandshake()
        return SecureStream(raw, tls, verified(tls, node), tls.session.peerCertificates.first().publicKey.encoded)
    }

    private fun parametersFor(current: SSLParameters, node: HubNode): SSLParameters = current.apply {
        protocols = arrayOf(PROTOCOL)
        applicationProtocols = arrayOf(HubContract.CHANNEL_ALPN)
        serverNames = listOf(SNIHostName(node.serverName))
        endpointIdentificationAlgorithm = null
        platform.preferGroups(this)
    }

    private fun verified(tls: SSLSocket, node: HubNode): ByteArray {
        val key = tls.session.peerCertificates.firstOrNull()?.publicKey?.encoded
        if (key == null || !node.isKey(key)) throw NodeKeyMismatchException()
        val agreed = tls.session.protocol == PROTOCOL && tls.applicationProtocol == HubContract.CHANNEL_ALPN
        val exporter = platform
            .exportKeyingMaterial(tls, HubContract.CHANNEL_EXPORTER_LABEL, HubContract.EXPORTER_BYTES)
            ?.takeIf { it.size == HubContract.EXPORTER_BYTES }
        if (!agreed || exporter == null) throw ContractViolation(ContractViolation.Reason.VERSION)
        return exporter
    }

    private companion object {
        const val PROTOCOL = "TLSv1.3"
    }
}
