package dev.proflyder.home.feature.vpn

import kotlinx.coroutines.flow.StateFlow

enum class VpnHoldState {
    RELEASED,
    STARTING,
    COVERED,
    SWITCHED_OFF,
    PERMISSION_NEEDED,
    OTHER_VPN,
    UNAVAILABLE,
}

interface VpnHold {
    val state: StateFlow<VpnHoldState>

    fun acquire()

    fun release()
}
