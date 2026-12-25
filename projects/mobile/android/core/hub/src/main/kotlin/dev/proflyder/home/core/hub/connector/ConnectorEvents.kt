package dev.proflyder.home.core.hub.connector

import agenthub.proto.channel.v1.DenyCode
import dev.proflyder.home.core.hub.HubFailure

enum class RefusedConnection {
    NO_ACCESS,
    NOT_THE_APP,
    TOO_MANY,
}

interface ConnectorEvents {
    fun onListening()

    fun onRefused(reason: RefusedConnection)

    fun onOpened(remainingSeconds: Int)

    fun onDenied(code: DenyCode)

    fun onUnreachable(reason: HubFailure)
}
