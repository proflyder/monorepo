package dev.proflyder.home.feature.nodes.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import dev.proflyder.home.core.theme.NotificationAccent
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.connector.AccessSession
import dev.proflyder.home.feature.nodes.connector.SessionKey
import dev.proflyder.home.feature.nodes.enrol.groupedCode
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.tap.AccessPromptDismissal
import dev.proflyder.home.feature.nodes.tap.TapIntents
import dev.proflyder.home.feature.push.AgentSignalKind
import dev.zacsweers.metro.Inject

@Inject
internal class NodeNotifications(
    private val context: Context,
    private val links: HomeLinks,
    private val accent: NotificationAccent,
) {
    fun access(sessions: Collection<AccessSession>): Notification {
        createChannel(ACCESS_CHANNEL, R.string.nodes_channel_access, NotificationManager.IMPORTANCE_LOW)
        val names = sessions.map { it.nodeName }.distinct().joinToString()
        return builder(ACCESS_CHANNEL)
            .setContentTitle(context.getString(R.string.nodes_notification_access_title))
            .setContentText(names)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(open(NodesRoutes.MACHINES))
            .addAction(0, context.getString(R.string.nodes_close_access), service(NodeAccessService::class.java, NodeAccessService.ACTION_CLOSE))
            .build()
    }

    fun signal(kind: AgentSignalKind, nodeId: String, nodeName: String): Notification {
        createChannel(SIGNAL_CHANNEL, R.string.nodes_channel_signals, NotificationManager.IMPORTANCE_DEFAULT)
        return builder(SIGNAL_CHANNEL)
            .setContentTitle(nodeName)
            .setContentText(context.getString(signalText(kind)))
            .setAutoCancel(true)
            .setCategory(NotificationCompat.CATEGORY_STATUS)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setContentIntent(activity(TapIntents.agent(context, nodeId)))
            .build()
    }

    fun accessPrompt(key: SessionKey, nodeName: String): Notification {
        createChannel(PROMPT_CHANNEL, R.string.nodes_channel_prompts, NotificationManager.IMPORTANCE_HIGH)
        return builder(PROMPT_CHANNEL)
            .setContentTitle(context.getString(R.string.nodes_prompt_access_title, nodeName))
            .setContentText(context.getString(R.string.nodes_prompt_access_text))
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setContentIntent(activity(TapIntents.access(context, key)))
            .setDeleteIntent(dismissal(key.nodeId))
            .build()
    }

    fun enrolment(code: String?): Notification {
        createChannel(ENROLMENT_CHANNEL, R.string.nodes_channel_enrolment, NotificationManager.IMPORTANCE_LOW)
        val text = context.getString(if (code == null) R.string.nodes_enrol_connecting else R.string.nodes_enrol_confirm)
        return builder(ENROLMENT_CHANNEL)
            .setContentTitle(code?.let { context.getString(R.string.nodes_notification_code, groupedCode(it)) } ?: context.getString(R.string.nodes_enrol_title))
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .setContentIntent(open(NodesRoutes.ENROL))
            .addAction(0, context.getString(CANCEL), service(EnrolmentService::class.java, EnrolmentService.ACTION_CANCEL))
            .build()
    }

    private fun builder(channel: String): NotificationCompat.Builder = NotificationCompat.Builder(context, channel)
        .setSmallIcon(R.drawable.nodes_ic_machine)
        .setColor(accent.color())

    private fun createChannel(id: String, name: Int, importance: Int) {
        val channel = NotificationChannel(id, context.getString(name), importance)
        channel.setShowBadge(importance > NotificationManager.IMPORTANCE_LOW)
        context.getSystemService(NotificationManager::class.java)?.createNotificationChannel(channel)
    }

    private fun open(route: String): PendingIntent? = links.to(route)?.let(::activity)

    private fun activity(intent: Intent): PendingIntent = PendingIntent.getActivity(context, 0, intent, FLAGS)

    private fun service(service: Class<out Service>, action: String): PendingIntent =
        PendingIntent.getService(context, 0, Intent(context, service).setAction(action), FLAGS)

    private fun dismissal(nodeId: String): PendingIntent =
        PendingIntent.getBroadcast(context, 0, AccessPromptDismissal.intent(context, nodeId), FLAGS)

    private fun signalText(kind: AgentSignalKind): Int = when (kind) {
        AgentSignalKind.FAILED -> R.string.nodes_signal_failed
        AgentSignalKind.NEEDS_APPROVAL -> R.string.nodes_signal_needs_approval
        AgentSignalKind.NEEDS_ANSWER -> R.string.nodes_signal_needs_answer
        AgentSignalKind.FINISHED, AgentSignalKind.RESOLVED -> R.string.nodes_signal_finished
    }

    private companion object {
        const val ACCESS_CHANNEL = "nodes_access"
        const val SIGNAL_CHANNEL = "nodes_signals"
        const val PROMPT_CHANNEL = "nodes_access_prompts"
        const val ENROLMENT_CHANNEL = "nodes_enrolment"
        val CANCEL = dev.proflyder.home.core.designsystem.R.string.ds_action_cancel
        const val FLAGS = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
    }
}
