package dev.proflyder.home.feature.nodes.hub

import android.net.ssl.SSLSockets
import android.os.Build
import dev.proflyder.home.core.hub.KeyExchangeGroups
import dev.proflyder.home.core.hub.TlsPlatform
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLParameters
import javax.net.ssl.SSLSocket

internal class AndroidTlsPlatform : TlsPlatform {
    override fun newContext(): SSLContext = SSLContext.getInstance("TLSv1.3")

    override fun preferGroups(parameters: SSLParameters) = KeyExchangeGroups.apply(parameters)

    override fun exportKeyingMaterial(socket: SSLSocket, label: String, length: Int): ByteArray? = when {
        Build.VERSION.SDK_INT < Build.VERSION_CODES.S -> null
        else -> SSLSockets.exportKeyingMaterial(socket, label, null, length)
    }
}
