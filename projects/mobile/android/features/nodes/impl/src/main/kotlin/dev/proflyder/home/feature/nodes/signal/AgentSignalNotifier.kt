package dev.proflyder.home.feature.nodes.signal

import android.annotation.SuppressLint
import android.content.Context
import androidx.core.app.NotificationManagerCompat
import dev.proflyder.home.core.ui.NotificationPermission
import dev.proflyder.home.feature.nodes.data.NodeStore
import dev.proflyder.home.feature.nodes.service.NodeNotifications
import dev.proflyder.home.feature.push.AgentSignal
import dev.proflyder.home.feature.push.AgentSignalKind
import dev.proflyder.home.feature.push.AgentSignalReceiver
import dev.zacsweers.metro.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

@Inject
internal class AgentSignalNotifier(
    private val context: Context,
    private val store: NodeStore,
    private val notifications: NodeNotifications,
    private val permission: NotificationPermission,
    private val scope: CoroutineScope,
) : AgentSignalReceiver {
    override fun received(signal: AgentSignal) {
        scope.launch { show(signal) }
    }

    @SuppressLint("MissingPermission")
    private suspend fun show(signal: AgentSignal) {
        val record = store.records.filterNotNull().first().firstOrNull { it.id == signal.nodeId } ?: return
        val manager = NotificationManagerCompat.from(context)
        val tag = "${signal.nodeId}/${signal.ref}"
        if (signal.kind == AgentSignalKind.RESOLVED) return manager.cancel(tag, NOTIFICATION_ID)
        if (!permission.granted()) return
        manager.notify(tag, NOTIFICATION_ID, notifications.signal(signal.kind, record.id, record.name))
    }

    private companion object {
        const val NOTIFICATION_ID = 73
    }
}
