package dev.proflyder.home.core.hub.connector

import java.net.InetSocketAddress

enum class ConnectionOwner {
    EXPECTED_APP,
    OTHER_APP,
    UNKNOWN,
}

fun interface OwnerCheck {
    fun ownerOf(client: InetSocketAddress, listener: InetSocketAddress): ConnectionOwner
}
