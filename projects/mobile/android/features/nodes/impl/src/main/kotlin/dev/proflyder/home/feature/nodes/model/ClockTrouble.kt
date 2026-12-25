package dev.proflyder.home.feature.nodes.model

import agenthub.proto.channel.v1.ClockFault
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.minutes

internal sealed interface ClockTrouble {
    data object NodeBootClock : ClockTrouble

    data object NodeDate : ClockTrouble

    data class Difference(val span: Duration) : ClockTrouble

    companion object {
        private val TOLERATED = 5.minutes

        fun of(fault: ClockFault, nodeMillis: Long, ownMillis: Long): ClockTrouble? = when (fault) {
            ClockFault.CLOCK_FAULT_BOOT_TIME -> NodeBootClock
            ClockFault.CLOCK_FAULT_WALL_TIME -> NodeDate
            else -> difference(nodeMillis, ownMillis)
        }

        private fun difference(nodeMillis: Long, ownMillis: Long): ClockTrouble? {
            if (nodeMillis <= 0) return null
            val span = (nodeMillis.milliseconds - ownMillis.milliseconds).absoluteValue
            return Difference(span).takeIf { span > TOLERATED }
        }
    }
}
