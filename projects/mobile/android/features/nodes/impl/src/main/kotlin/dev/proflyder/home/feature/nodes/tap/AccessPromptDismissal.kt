package dev.proflyder.home.feature.nodes.tap

import agenthub.protocol.KeyIds
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.net.toUri
import dev.proflyder.home.core.runtime.appGraph
import dev.proflyder.home.feature.nodes.service.NodesInjector
import dev.zacsweers.metro.Inject

class AccessPromptDismissal : BroadcastReceiver() {
    @Inject
    internal lateinit var prompts: AccessPrompts

    override fun onReceive(context: Context, intent: Intent) {
        val nodeId = intent.data?.schemeSpecificPart?.takeIf(KeyIds::isId) ?: return
        context.appGraph<NodesInjector>().inject(this)
        prompts.answered(nodeId)
    }

    internal companion object {
        fun intent(context: Context, nodeId: String): Intent =
            Intent(context, AccessPromptDismissal::class.java).setData("nodes:$nodeId".toUri())
    }
}
