package dev.proflyder.home.feature.nodes.connector

import android.content.Intent
import dev.proflyder.home.feature.vpn.VpnHold
import dev.proflyder.home.feature.vpn.VpnHoldState
import dev.zacsweers.metro.Inject

@Inject
internal class StockAppDoor(
    private val sessions: AccessSessions,
    private val apps: StockApps,
    private val hold: VpnHold,
) {
    fun open(nodeId: String): Intent? {
        val session = sessions.state.value[SessionKey(nodeId, T3_APP_ID)]
        val isOpen = session?.isListening == true && hold.state.value == VpnHoldState.COVERED
        return if (isOpen && apps.state(T3_APP_ID) == StockAppState.READY) apps.launchIntent(T3_APP_ID) else null
    }
}
