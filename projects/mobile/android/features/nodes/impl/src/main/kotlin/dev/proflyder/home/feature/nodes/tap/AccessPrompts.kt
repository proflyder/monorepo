package dev.proflyder.home.feature.nodes.tap

import android.annotation.SuppressLint
import android.content.Context
import androidx.core.app.NotificationManagerCompat
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.core.ui.NotificationPermission
import dev.proflyder.home.feature.nodes.connector.AccessSessions
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.connector.StockAppState
import dev.proflyder.home.feature.nodes.connector.StockApps
import dev.proflyder.home.feature.nodes.data.NodeStore
import dev.proflyder.home.feature.nodes.model.NodeRecord
import dev.proflyder.home.feature.nodes.service.NodeNotifications
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlin.time.Duration.Companion.minutes
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

@SingleIn(AppScope::class)
@Inject
internal class AccessPrompts(
    private val context: Context,
    private val sessions: AccessSessions,
    private val store: NodeStore,
    private val apps: StockApps,
    private val notifications: NodeNotifications,
    private val permission: NotificationPermission,
    private val clock: Clock,
    private val scope: CoroutineScope,
) : AppStartable {
    private val manager by lazy { NotificationManagerCompat.from(context) }
    private val shown = mutableSetOf<String>()
    private val quietUntil = mutableMapOf<String, Long>()

    override fun start() {
        scope.launch { sessions.knocks.collect(::ask) }
        scope.launch { openNodes().collect { it.forEach(::withdraw) } }
        scope.launch { store.records.filterNotNull().collect(::keepOnly) }
    }

    @Synchronized
    fun answered(nodeId: String) {
        shown -= nodeId
        quietUntil[nodeId] = clock.elapsedNanos() + QUIET.inWholeNanoseconds
    }

    @SuppressLint("MissingPermission")
    @Synchronized
    fun ask(key: SessionKey) {
        val record = store.records.value.orEmpty().firstOrNull { it.id == key.nodeId } ?: return
        if (isSilenced(key.nodeId) || !canOpen(key)) return
        shown += key.nodeId
        manager.notify(key.nodeId, NOTIFICATION_ID, notifications.accessPrompt(key, record.name))
    }

    private fun isSilenced(nodeId: String): Boolean =
        nodeId in shown || clock.elapsedNanos() < (quietUntil[nodeId] ?: Long.MIN_VALUE)

    private fun canOpen(key: SessionKey): Boolean =
        key !in sessions.state.value && permission.granted() && apps.state(key.appId) == StockAppState.READY

    private fun openNodes() =
        sessions.state.map { open -> open.keys.map(SessionKey::nodeId).toSet() }.distinctUntilChanged()

    @Synchronized
    private fun keepOnly(records: List<NodeRecord>) =
        (shown - records.map(NodeRecord::id).toSet()).forEach(::withdraw)

    @Synchronized
    private fun withdraw(nodeId: String) {
        shown -= nodeId
        manager.cancel(nodeId, NOTIFICATION_ID)
    }

    companion object {
        const val NOTIFICATION_ID = 74
        private val QUIET = 10.minutes
    }
}
