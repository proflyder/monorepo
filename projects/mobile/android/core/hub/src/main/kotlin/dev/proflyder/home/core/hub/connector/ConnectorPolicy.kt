package dev.proflyder.home.core.hub.connector

import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

data class ConnectorPolicy(
    val maxConnections: Int = 24,
    val backlog: Int = 16,
    val redialPause: Duration = 500.milliseconds,
    val holdLimit: Duration = 8.seconds,
)
