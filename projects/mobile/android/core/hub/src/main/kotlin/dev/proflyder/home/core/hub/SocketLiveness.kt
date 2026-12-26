package dev.proflyder.home.core.hub

import java.net.Socket

fun interface SocketLiveness {
    fun watch(socket: Socket)
}
