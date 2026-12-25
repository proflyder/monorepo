package dev.proflyder.home.core.hub

import javax.net.ssl.SSLContext
import javax.net.ssl.SSLParameters
import javax.net.ssl.SSLSocket

interface TlsPlatform {
    fun newContext(): SSLContext

    fun preferGroups(parameters: SSLParameters)

    fun exportKeyingMaterial(socket: SSLSocket, label: String, length: Int): ByteArray?
}

object KeyExchangeGroups {
    val PREFERRED: List<String> = listOf("X25519MLKEM768", "X25519", "secp256r1")

    fun apply(parameters: SSLParameters) {
        runCatching {
            SSLParameters::class.java.getMethod("setNamedGroups", Array<String>::class.java)
                .invoke(parameters, PREFERRED.toTypedArray())
        }
    }
}
