package dev.proflyder.home.feature.vpn.transport

import com.wireguard.android.backend.Tunnel
import dev.proflyder.home.feature.vpn.transport.wireguard.HomeTunnel
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeTunnelTest {
    @Test
    fun aTunnelStoppedByTheSystemIsNoLongerRunning() {
        val tunnel = HomeTunnel()
        tunnel.running.value = true
        tunnel.onStateChange(Tunnel.State.UP)
        assertTrue(tunnel.running.value)
        tunnel.onStateChange(Tunnel.State.DOWN)
        assertFalse(tunnel.running.value)
    }
}
