package dev.proflyder.home.feature.system.data

import dev.proflyder.home.core.runtime.tickerFlow
import dev.proflyder.home.feature.system.SystemRepository
import dev.proflyder.home.feature.system.SystemState
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.transformLatest
import kotlinx.coroutines.flow.updateAndGet

internal data class SystemRefreshPolicy(
    val period: Duration = 30.seconds,
    val stopTimeout: Duration = 5.seconds,
)

internal class PollingSystemRepository(
    private val load: suspend () -> SystemLoad,
    scope: CoroutineScope,
    policy: SystemRefreshPolicy,
) : SystemRepository {
    private val current = MutableStateFlow(SystemState())
    private val requests = MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)

    @OptIn(ExperimentalCoroutinesApi::class)
    override val state: StateFlow<SystemState> = merge(tickerFlow(policy.period).map { false }, requests.map { true })
        .transformLatest { byUser ->
            emit(current.updateAndGet { it.copy(loading = true, refreshing = it.refreshing || byUser) })
            emit(current.updateAndGet { it.applied(load()) })
        }
        .stateIn(scope, SharingStarted.WhileSubscribed(policy.stopTimeout.inWholeMilliseconds), current.value)

    override fun refresh() {
        requests.tryEmit(Unit)
    }

    private fun SystemState.applied(result: SystemLoad): SystemState =
        SystemState(loading = false, snapshot = snapshot.updatedWith(result.snapshot), error = result.failure)
}
