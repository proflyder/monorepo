package dev.proflyder.home.feature.vpn.connect

import dev.proflyder.home.feature.vpn.VpnConnection
import dev.proflyder.home.feature.vpn.VpnController
import dev.proflyder.home.feature.vpn.VpnHold
import dev.proflyder.home.feature.vpn.VpnHoldState
import dev.proflyder.home.feature.vpn.VpnProfiles
import dev.proflyder.home.feature.vpn.isActive
import dev.proflyder.home.feature.vpn.knownProfile
import dev.proflyder.home.feature.vpn.tunnel.VpnPermission
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.runningFold
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update

internal data class HeldTunnel(
    val attempt: Int,
    val startedByHold: Boolean,
    val choiceBefore: UserVpnChoice?,
)

@OptIn(ExperimentalCoroutinesApi::class)
@SingleIn(AppScope::class)
@Inject
internal class TunnelHold(
    private val controller: VpnController,
    private val profiles: VpnProfiles,
    private val permission: VpnPermission,
    private val userIntent: UserVpnIntent,
    scope: CoroutineScope,
) : VpnHold {
    private val mutableHeld = MutableStateFlow<HeldTunnel?>(null)
    private val releasedChannel = Channel<HeldTunnel>(Channel.UNLIMITED)

    val held: StateFlow<HeldTunnel?> = mutableHeld.asStateFlow()

    val released: Flow<HeldTunnel> = releasedChannel.receiveAsFlow()

    override val state: StateFlow<VpnHoldState> = mutableHeld
        .flatMapLatest { held -> held?.let { stateWhileHeld() } ?: flowOf(VpnHoldState.RELEASED) }
        .stateIn(scope, SharingStarted.Eagerly, VpnHoldState.RELEASED)

    override fun acquire() {
        val choice = userIntent.withdraw()
        mutableHeld.update { it?.copy(attempt = it.attempt + 1) ?: firstAttempt(choice) }
    }

    override fun release() {
        val held = mutableHeld.value ?: return
        mutableHeld.value = null
        userIntent.restore(held.choiceBefore)
        releasedChannel.trySend(held)
    }

    private fun firstAttempt(choice: UserVpnChoice?) = HeldTunnel(
        attempt = 1,
        startedByHold = !controller.connection.value.isActive,
        choiceBefore = choice,
    )

    private fun stateWhileHeld(): Flow<VpnHoldState> = combine(
        controller.connection.runningFold(Seen(), Seen::next),
        userIntent.choice,
        profiles.state,
    ) { seen, choice, profile -> stateOf(seen, choice, hasProfile = profile.knownProfile != null) }

    private fun stateOf(seen: Seen, choice: UserVpnChoice?, hasProfile: Boolean): VpnHoldState {
        val connection = seen.connection
        return when {
            connection is VpnConnection.Connected -> coverOf(connection)
            choice?.wish == TunnelWish.DOWN -> VpnHoldState.SWITCHED_OFF
            !permission.granted() -> VpnHoldState.PERMISSION_NEEDED
            connection.isActive -> VpnHoldState.STARTING
            seen.wasActive || !hasProfile || connection != VpnConnection.Disconnected -> VpnHoldState.UNAVAILABLE
            else -> VpnHoldState.STARTING
        }
    }

    private fun coverOf(connection: VpnConnection.Connected): VpnHoldState = when (connection.transport.external) {
        true -> VpnHoldState.OTHER_VPN
        false -> VpnHoldState.COVERED
    }

    private data class Seen(
        val connection: VpnConnection = VpnConnection.Disconnected,
        val wasActive: Boolean = false,
    ) {
        fun next(now: VpnConnection) = Seen(now, wasActive || now.isActive)
    }
}
