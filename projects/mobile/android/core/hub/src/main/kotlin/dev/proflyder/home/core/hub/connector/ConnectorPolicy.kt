package dev.proflyder.home.core.hub.connector

import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds

data class ConnectorPolicy(
    val maxConnections: Int = 24,
    val backlog: Int = 16,
    val redialDelays: List<Duration> = listOf(250.milliseconds, 750.milliseconds, 2000.milliseconds),
)
