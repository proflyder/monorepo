package dev.proflyder.home.feature.nodes.tap

import dev.proflyder.home.core.model.Clock
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import java.util.concurrent.ConcurrentHashMap
import kotlin.time.Duration.Companion.minutes

@SingleIn(AppScope::class)
@Inject
internal class AccessQuiet(private val clock: Clock) {
    private val until = ConcurrentHashMap<String, Long>()

    fun begin(nodeId: String) {
        until[nodeId] = clock.elapsedNanos() + LENGTH.inWholeNanoseconds
    }

    fun isOn(nodeId: String): Boolean = until[nodeId]?.let { clock.elapsedNanos() < it } == true

    private companion object {
        val LENGTH = 10.minutes
    }
}
