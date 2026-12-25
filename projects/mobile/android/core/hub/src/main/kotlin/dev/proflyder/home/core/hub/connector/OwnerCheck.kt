package dev.proflyder.home.core.hub.connector

import java.net.InetSocketAddress

fun interface OwnerCheck {
    fun isExpectedApp(client: InetSocketAddress, listener: InetSocketAddress): Boolean
}
