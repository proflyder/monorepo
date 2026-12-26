package dev.proflyder.home.feature.nodes.service

import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.IBinder
import androidx.core.app.ServiceCompat
import dev.proflyder.home.core.model.AppLogger
import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.core.runtime.appGraph
import dev.proflyder.home.feature.nodes.enrol.EnrolStage
import dev.proflyder.home.feature.nodes.enrol.EnrolmentRun
import dev.zacsweers.metro.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

class EnrolmentService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var isObserving = false

    @Inject
    internal lateinit var run: EnrolmentRun

    @Inject
    internal lateinit var notifications: NodeNotifications

    override fun onCreate() {
        super.onCreate()
        appGraph<NodesInjector>().inject(this)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        promote(run.stage.value as? EnrolStage.Running)
        if (intent?.action == ACTION_CANCEL) run.cancel()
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
        scope.launch { run.stage.collect(::render) }
    }

    private fun render(stage: EnrolStage) {
        if (stage is EnrolStage.Running) return promote(stage)
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun promote(stage: EnrolStage.Running?) =
        ServiceCompat.startForeground(this, NOTIFICATION_ID, notifications.enrolment(stage?.code), specialUseType())

    companion object {
        internal const val ACTION_CANCEL = "dev.proflyder.home.nodes.CANCEL_ENROLMENT"
        internal const val NOTIFICATION_ID = 4_311
    }
}

@Inject
internal class EnrolmentServiceStarter(
    private val context: Context,
    private val run: EnrolmentRun,
    private val logger: AppLogger,
    private val scope: CoroutineScope,
) : AppStartable {
    override fun start() {
        scope.launch {
            run.stage.map { it is EnrolStage.Running }.distinctUntilChanged().filter { it }
                .collect { context.startInForeground(EnrolmentService::class.java, logger) }
        }
    }
}
