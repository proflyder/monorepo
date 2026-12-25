package dev.proflyder.home.core.hub

import agenthub.proto.channel.v1.ClientFrame
import agenthub.proto.channel.v1.GuardFrame
import agenthub.protocol.HubContract
import java.io.Closeable
import java.net.InetAddress
import java.net.Socket
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors
import javax.net.ssl.ExtendedSSLSession
import javax.net.ssl.SNIHostName
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLParameters
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.SSLSocket
import javax.net.ssl.X509TrustManager
import org.conscrypt.Conscrypt

internal class ConscryptPlatform : TlsPlatform {
    override fun newContext(): SSLContext = SSLContext.getInstance("TLSv1.3", provider)

    override fun preferGroups(parameters: SSLParameters) = KeyExchangeGroups.apply(parameters)

    override fun exportKeyingMaterial(socket: SSLSocket, label: String, length: Int): ByteArray? =
        Conscrypt.exportKeyingMaterial(socket, label, null, length)

    companion object {
        val provider = Conscrypt.newProviderBuilder().build()
    }
}

internal class PeerSetup(
    val alpn: String = HubContract.CHANNEL_ALPN,
    val protocol: String = "TLSv1.3",
    val acceptedClient: ByteArray? = null,
)

internal class PeerSession(private val socket: SSLSocket, val exporter: ByteArray?) {
    private val frames = FrameStream(socket.inputStream, socket.outputStream)
    val input get() = socket.inputStream
    val output get() = socket.outputStream
    val clientKey: ByteArray = socket.session.peerCertificates.first().publicKey.encoded
    val serverName: String = (socket.session as ExtendedSSLSession).requestedServerNames
        .filterIsInstance<SNIHostName>()
        .single()
        .asciiName

    fun read(): ClientFrame = frames.read(ClientFrame.parser())

    fun answer(request: ClientFrame, fill: GuardFrame.Builder.() -> Unit) =
        frames.write(GuardFrame.newBuilder().setVersion(HubContract.CHANNEL_VERSIONS.max).setRequestId(request.requestId).apply(fill).build())

    fun close() = socket.close()
}

internal class TestPeer(
    val identity: ChannelIdentity = TestKeys.identity(),
    private val setup: PeerSetup = PeerSetup(),
    private val serve: PeerSession.() -> Unit,
) : Closeable {
    private val workers = Executors.newCachedThreadPool { Thread(it).apply { isDaemon = true } }
    private val sockets = CopyOnWriteArrayList<Socket>()
    private val server = listen()
    val port: Int get() = server.localPort
    val sessions = CopyOnWriteArrayList<PeerSession>()

    init {
        workers.execute(::acceptAll)
    }

    fun node(pinnedKey: ByteArray = identity.publicKeySpki) =
        HubNode(RelayAddress("127.0.0.1", port), agenthub.protocol.KeyIds.digest(pinnedKey))

    override fun close() {
        server.close()
        sockets.forEach { runCatching { it.close() } }
        workers.shutdownNow()
    }

    private fun listen(): SSLServerSocket {
        val context = SSLContext.getInstance("TLSv1.3", ConscryptPlatform.provider)
        context.init(arrayOf(PeerKeyManager(identity)), arrayOf(ClientTrust(setup.acceptedClient)), null)
        val socket = context.serverSocketFactory.createServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
        return (socket as SSLServerSocket).apply { needClientAuth = true }
    }

    private fun acceptAll() {
        while (!server.isClosed) {
            val socket = runCatching { server.accept() as SSLSocket }.getOrNull() ?: return
            sockets += socket
            workers.execute { runCatching { session(socket) } }
        }
    }

    private fun session(socket: SSLSocket) = socket.use {
        shakeHands(it)
        val exporter = Conscrypt.exportKeyingMaterial(it, HubContract.CHANNEL_EXPORTER_LABEL, null, HubContract.EXPORTER_BYTES)
        PeerSession(it, exporter).also(sessions::add).serve()
    }

    private fun shakeHands(socket: SSLSocket) {
        socket.sslParameters = socket.sslParameters.apply {
            protocols = arrayOf(setup.protocol)
            applicationProtocols = arrayOf(setup.alpn)
        }
        socket.startHandshake()
    }
}

private class PeerKeyManager(private val identity: ChannelIdentity) : javax.net.ssl.X509ExtendedKeyManager() {
    override fun getServerAliases(keyType: String?, issuers: Array<out java.security.Principal>?) = arrayOf("node")

    override fun getClientAliases(keyType: String?, issuers: Array<out java.security.Principal>?): Array<String>? = null

    override fun chooseServerAlias(keyType: String?, issuers: Array<out java.security.Principal>?, socket: Socket?) = "node"

    override fun chooseEngineServerAlias(
        keyType: String?,
        issuers: Array<out java.security.Principal>?,
        engine: javax.net.ssl.SSLEngine?,
    ) = "node"

    override fun chooseClientAlias(
        keyType: Array<out String>?,
        issuers: Array<out java.security.Principal>?,
        socket: Socket?,
    ): String? = null

    override fun getCertificateChain(alias: String?) = arrayOf(identity.certificate)

    override fun getPrivateKey(alias: String?) = identity.privateKey
}

private class ClientTrust(private val accepted: ByteArray?) : X509TrustManager {
    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        val key = chain?.firstOrNull()?.publicKey?.encoded ?: throw CertificateException("no key")
        if (accepted != null && !accepted.contentEquals(key)) throw CertificateException("unknown key")
    }

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) = Unit

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}
