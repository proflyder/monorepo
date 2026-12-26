package dev.proflyder.home.feature.nodes.tap

import android.content.Intent
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.connector.StockAppDoor
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import dev.proflyder.home.feature.nodes.service.HomeLinks
import dev.zacsweers.metro.Inject

@Inject
internal class NotificationTaps(
    private val door: StockAppDoor,
    private val prompts: AccessPrompts,
    private val requests: AccessRequests,
    private val links: HomeLinks,
) {
    fun targets(tap: Intent): List<Intent> {
        val nodeId = TapIntents.nodeOf(tap) ?: return emptyList()
        if (tap.action == TapIntents.ACTION_ACCESS) ask(nodeId, tap)
        val stockApp = if (tap.action == TapIntents.ACTION_AGENT) door.open(SessionKey(nodeId, T3_APP_ID)) else null
        return listOfNotNull(stockApp, links.to(NodesRoutes.node(nodeId)))
    }

    private fun ask(nodeId: String, tap: Intent) {
        prompts.answered(nodeId)
        TapIntents.appOf(tap)?.let { requests.put(SessionKey(nodeId, it)) }
    }
}
