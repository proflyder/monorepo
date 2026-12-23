package dev.proflyder.home.feature.vpn.transport.wireguard

import com.wireguard.android.backend.Tunnel
import kotlinx.coroutines.flow.MutableStateFlow

internal class HomeTunnel : Tunnel {
    val running = MutableStateFlow(false)

    override fun getName(): String = NAME

    override fun onStateChange(newState: Tunnel.State) {
        if (newState == Tunnel.State.DOWN) running.value = false
    }

    private companion object {
        const val NAME = "home"
    }
}
