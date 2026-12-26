package dev.proflyder.home.feature.nodes.tap

import agenthub.protocol.KeyIds
import android.content.Context
import android.content.Intent
import androidx.core.net.toUri
import dev.proflyder.home.feature.nodes.connector.SessionKey

internal object TapIntents {
    const val ACTION_AGENT = "dev.proflyder.home.nodes.AGENT"
    const val ACTION_ACCESS = "dev.proflyder.home.nodes.ASK_ACCESS"
    private const val APP = "app"
    private const val NODE = "node"

    fun agent(context: Context, nodeId: String): Intent = tap(context, ACTION_AGENT, nodeId)

    fun access(context: Context, key: SessionKey): Intent = tap(context, ACTION_ACCESS, key.nodeId).putExtra(APP, key.appId)

    fun nodeOf(intent: Intent): String? = intent.getStringExtra(NODE)?.takeIf(KeyIds::isId)

    fun appOf(intent: Intent): String? = intent.getStringExtra(APP)?.takeIf(KeyIds::isAppId)

    private fun tap(context: Context, action: String, nodeId: String): Intent =
        Intent(context, NotificationTapActivity::class.java)
            .setAction(action)
            .setData("nodes:$nodeId".toUri())
            .putExtra(NODE, nodeId)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
}
