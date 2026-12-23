package dev.proflyder.home.feature.vpn.data

import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.runtime.AppActivation
import dev.proflyder.home.core.runtime.AppForeground
import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.feature.vpn.HomeNetworkState
import dev.proflyder.home.feature.vpn.NetworkEnvironment
import dev.proflyder.home.feature.vpn.VpnConnection
import dev.proflyder.home.feature.vpn.VpnController
import dev.proflyder.home.feature.vpn.VpnProfiles
import dev.zacsweers.metro.Inject
import kotlin.time.Duration.Companion.hours
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

@OptIn(ExperimentalCoroutinesApi::class)
@Inject
internal class VpnProfileSync(
    private val connection: ConnectionSettingsStore,
    private val profiles: VpnProfiles,
    private val environment: NetworkEnvironment,
    private val controller: VpnController,
    private val activation: AppActivation,
    private val foreground: AppForeground,
    private val clock: Clock,
    private val scope: CoroutineScope,
) : AppStartable {
    private var refreshedNanos: Long? = null

    override fun start() {
        scope.launch {
            activation.awaitActive()
            configured().filter { it }.collect { profiles.ensure() }
        }
        scope.launch {
            activation.awaitActive()
            reachable().filter { it }.collect { refreshIfOld() }
        }
    }

    private fun configured(): Flow<Boolean> =
        connection.config.map { it.isConfigured && it.hasToken }.distinctUntilChanged()

    private fun reachable(): Flow<Boolean> = combine(configured(), foreground.state.map { it.foreground }, Boolean::and)
        .distinctUntilChanged()
        .flatMapLatest { watching -> if (watching) serverInReach() else flowOf(false) }
        .distinctUntilChanged()

    private fun serverInReach(): Flow<Boolean> = combine(environment.state, controller.connection) { network, tunnel ->
        network is HomeNetworkState.Home || tunnel is VpnConnection.Connected
    }

    private suspend fun refreshIfOld() {
        val last = refreshedNanos
        if (last != null && clock.elapsedNanos() - last < REFRESH_EVERY.inWholeNanoseconds) return
        if (profiles.refresh()) refreshedNanos = clock.elapsedNanos()
    }

    private companion object {
        val REFRESH_EVERY = 1.hours
    }
}
