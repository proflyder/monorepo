package dev.proflyder.home.feature.nodes.connector

import android.content.Intent
import dev.proflyder.home.feature.vpn.VpnHold
import dev.proflyder.home.feature.vpn.VpnHoldState
import dev.zacsweers.metro.Inject
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine

@Inject
internal class StockAppDoor(
    private val sessions: AccessSessions,
    private val apps: StockApps,
    private val hold: VpnHold,
) {
    fun open(key: SessionKey): Intent? {
        val isOpen = sessions.state.value[key]?.isListening == true && hold.state.value == VpnHoldState.COVERED
        return if (isOpen && apps.state(key.appId) == StockAppState.READY) apps.launchIntent(key.appId) else null
    }

    fun openings(key: SessionKey): Flow<Intent?> = combine(sessions.state, hold.state) { _, _ -> open(key) }
}
