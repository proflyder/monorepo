package dev.proflyder.home.core.hub

import java.net.Socket
import java.security.Principal
import java.security.PrivateKey
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.SSLEngine
import javax.net.ssl.X509ExtendedKeyManager
import javax.net.ssl.X509ExtendedTrustManager

internal class NodeKeyMismatchException : CertificateException("The node key does not match the enrolled one")

internal class NodeKeyTrust(private val node: HubNode) : X509ExtendedTrustManager() {
    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) = requireNodeKey(chain)

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?, socket: Socket?) =
        requireNodeKey(chain)

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?, engine: SSLEngine?) =
        requireNodeKey(chain)

    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) = refuse()

    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?, socket: Socket?) = refuse()

    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?, engine: SSLEngine?) = refuse()

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()

    private fun requireNodeKey(chain: Array<out X509Certificate>?) {
        val key = chain?.firstOrNull()?.publicKey?.encoded
        if (key == null || !node.isKey(key)) throw NodeKeyMismatchException()
    }

    private fun refuse(): Nothing = throw CertificateException("This side is never a server")
}

internal class ChannelKeyManager(private val identity: ChannelIdentity) : X509ExtendedKeyManager() {
    override fun chooseClientAlias(keyType: Array<out String>?, issuers: Array<out Principal>?, socket: Socket?) = ALIAS

    override fun chooseEngineClientAlias(keyType: Array<out String>?, issuers: Array<out Principal>?, engine: SSLEngine?) =
        ALIAS

    override fun getCertificateChain(alias: String?): Array<X509Certificate> = arrayOf(identity.certificate)

    override fun getPrivateKey(alias: String?): PrivateKey = identity.privateKey

    override fun getClientAliases(keyType: String?, issuers: Array<out Principal>?): Array<String> = arrayOf(ALIAS)

    override fun getServerAliases(keyType: String?, issuers: Array<out Principal>?): Array<String>? = null

    override fun chooseServerAlias(keyType: String?, issuers: Array<out Principal>?, socket: Socket?): String? = null

    private companion object {
        const val ALIAS = "channel"
    }
}
