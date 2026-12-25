package dev.proflyder.home.feature.nodes.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import androidx.core.net.toUri
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.core.theme.NotificationAccent
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.connector.AccessSession
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.push.AgentSignalKind
import dev.proflyder.home.feature.push.PushIntents
import dev.zacsweers.metro.Inject

@Inject
internal class NodeNotifications(
    private val context: Context,
    private val token: IntentToken,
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
            .addAction(0, context.getString(R.string.nodes_close_access), closeAccess())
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
            .setContentIntent(open(NodesRoutes.node(nodeId)))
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

    private fun open(route: String): PendingIntent? {
        val intent = context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return null
        intent.setData("nodes:$route".toUri())
            .putExtra(PushIntents.EXTRA_DEEP_LINK, route)
            .putExtra(PushIntents.EXTRA_DEEP_LINK_TOKEN, token.current())
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        return PendingIntent.getActivity(context, REQUEST_OPEN, intent, FLAGS)
    }

    private fun closeAccess(): PendingIntent {
        val intent = Intent(context, NodeAccessService::class.java).setAction(NodeAccessService.ACTION_CLOSE)
        return PendingIntent.getService(context, REQUEST_CLOSE, intent, FLAGS)
    }

    private fun signalText(kind: AgentSignalKind): Int = when (kind) {
        AgentSignalKind.FAILED -> R.string.nodes_signal_failed
        AgentSignalKind.NEEDS_APPROVAL -> R.string.nodes_signal_needs_approval
        AgentSignalKind.NEEDS_ANSWER -> R.string.nodes_signal_needs_answer
        AgentSignalKind.FINISHED, AgentSignalKind.RESOLVED -> R.string.nodes_signal_finished
    }

    private companion object {
        const val ACCESS_CHANNEL = "nodes_access"
        const val SIGNAL_CHANNEL = "nodes_signals"
        const val REQUEST_OPEN = 1
        const val REQUEST_CLOSE = 2
        const val FLAGS = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
    }
}
