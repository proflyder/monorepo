package dev.proflyder.home.feature.nodes.hub

import android.os.ParcelFileDescriptor
import android.system.Os
import android.system.OsConstants
import dev.proflyder.home.core.hub.SocketLiveness
import java.net.Socket

internal class AndroidSocketLiveness : SocketLiveness {
    override fun watch(socket: Socket) {
        socket.keepAlive = true
        runCatching { ParcelFileDescriptor.fromSocket(socket).use(::limitSilence) }
    }

    private fun limitSilence(socket: ParcelFileDescriptor) = OPTIONS.forEach { (option, value) ->
        Os.setsockoptInt(socket.fileDescriptor, OsConstants.IPPROTO_TCP, option, value)
    }

    private companion object {
        const val TCP_KEEPIDLE = 4
        const val TCP_KEEPINTVL = 5
        val OPTIONS = mapOf(
            TCP_KEEPIDLE to 15,
            TCP_KEEPINTVL to 5,
            OsConstants.TCP_USER_TIMEOUT to 30_000,
        )
    }
}
