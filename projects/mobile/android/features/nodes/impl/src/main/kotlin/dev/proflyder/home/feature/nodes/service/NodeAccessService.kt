package dev.proflyder.home.feature.nodes.service

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import dev.proflyder.home.core.model.AppLogger
import dev.proflyder.home.core.model.warn
import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.core.runtime.appGraph
import dev.proflyder.home.feature.nodes.access.NodeBoard
import dev.proflyder.home.feature.nodes.connector.AccessSession
import dev.proflyder.home.feature.nodes.connector.AccessSessions
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.zacsweers.metro.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.distinctUntilChangedBy
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

class NodeAccessService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var isObserving = false

    @Inject
    internal lateinit var sessions: AccessSessions

    @Inject
    internal lateinit var board: NodeBoard

    @Inject
    internal lateinit var notifications: NodeNotifications

    @Inject
    internal lateinit var appScope: CoroutineScope

    override fun onCreate() {
        super.onCreate()
        appGraph<NodesInjector>().inject(this)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        promote(sessions.state.value)
        if (intent?.action == ACTION_CLOSE) appScope.launch { board.closeAllOwnAccess() }
        observe()
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun observe() {
        if (isObserving) return
        isObserving = true
        scope.launch { sessions.state.distinctUntilChangedBy { it.keys }.collect(::render) }
    }

    private fun render(open: Map<SessionKey, AccessSession>) {
        if (open.isNotEmpty()) return promote(open)
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun promote(open: Map<SessionKey, AccessSession>) =
        ServiceCompat.startForeground(this, NOTIFICATION_ID, notifications.access(open.values), foregroundType())

    private fun foregroundType(): Int = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
        else -> 0
    }

    companion object {
        internal const val ACTION_CLOSE = "dev.proflyder.home.nodes.CLOSE_ACCESS"
        internal const val NOTIFICATION_ID = 4_310
    }
}

@Inject
internal class NodeAccessServiceStarter(
    private val context: Context,
    private val sessions: AccessSessions,
    private val logger: AppLogger,
    private val scope: CoroutineScope,
) : AppStartable {
    override fun start() {
        scope.launch {
            sessions.state.map { it.isNotEmpty() }.distinctUntilChanged().filter { it }.collect { startService() }
        }
    }

    private fun startService() {
        runCatching { ContextCompat.startForegroundService(context, Intent(context, NodeAccessService::class.java)) }
            .onFailure { logger.warn(TAG, "The access service did not start", it) }
    }

    private companion object {
        const val TAG = "NodeAccess"
    }
}
