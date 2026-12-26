package dev.proflyder.home.feature.nodes.tap

import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlin.time.Duration.Companion.minutes
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

internal data class AccessRequest(val key: SessionKey, val validUntilNanos: Long)

@SingleIn(AppScope::class)
@Inject
internal class AccessRequests(private val clock: Clock) {
    private val mutable = MutableStateFlow<AccessRequest?>(null)

    val waiting: StateFlow<AccessRequest?> = mutable.asStateFlow()

    fun put(key: SessionKey) {
        mutable.value = AccessRequest(key, clock.elapsedNanos() + VALID.inWholeNanoseconds)
    }

    fun take(request: AccessRequest): SessionKey? {
        val isTaken = mutable.compareAndSet(request, null)
        return request.key.takeIf { isTaken && clock.elapsedNanos() < request.validUntilNanos }
    }

    private companion object {
        val VALID = 1.minutes
    }
}
