package dev.proflyder.home.feature.secrets.data

import dev.proflyder.home.core.model.Clock
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

@SingleIn(AppScope::class)
@Inject
class StepUpSession(
    private val clock: Clock,
    private val scope: CoroutineScope,
) {
    private val mutableActive = MutableStateFlow(false)
    private var session: String? = null
    private var expiresAtNanos: Long = 0
    private var expiry: Job? = null

    val active: StateFlow<Boolean> = mutableActive.asStateFlow()

    fun start(value: String, expiresInSeconds: Long) {
        val lifetime = expiresInSeconds.seconds
        expiry?.cancel()
        session = value
        expiresAtNanos = clock.elapsedNanos() + lifetime.inWholeNanoseconds
        mutableActive.value = true
        expiry = scope.launch {
            delay(lifetime)
            if (session == value) clear()
        }
    }

    fun current(): String? {
        val valid = session?.takeIf { clock.elapsedNanos() < expiresAtNanos }
        if (valid == null) clear()
        return valid
    }

    fun clear() {
        session = null
        expiresAtNanos = 0
        mutableActive.value = false
        expiry?.cancel()
        expiry = null
    }
}
