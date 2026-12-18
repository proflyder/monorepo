package dev.proflyder.home.feature.music.media

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.drawable.Icon
import android.media.session.MediaSession
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerAction
import dev.proflyder.home.core.model.StationPlayer
import dev.proflyder.home.feature.music.impl.R

internal class PlayerNotification(private val context: Context) {
    private val manager = context.getSystemService(NotificationManager::class.java)

    fun show(token: MediaSession.Token, player: StationPlayer, artwork: Bitmap?, openToken: String) {
        ensureChannel()
        manager.notify(NOTIFICATION_ID, build(token, player, artwork, openToken))
    }

    fun cancel() = manager.cancel(NOTIFICATION_ID)

    private fun build(token: MediaSession.Token, player: StationPlayer, artwork: Bitmap?, openToken: String): Notification {
        val actions = actionsOf(player)
        return Notification.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.music_ic_notification)
            .setContentTitle(player.title)
            .setContentText(player.artist.ifEmpty { player.album })
            .setLargeIcon(artwork)
            .setContentIntent(PlayerIntents.open(context, openToken))
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setCategory(Notification.CATEGORY_TRANSPORT)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .setTimeoutAfter(timeoutOf(player))
            .setActions(*actions.toTypedArray())
            .setStyle(Notification.MediaStyle().setMediaSession(token).setShowActionsInCompactView(*compactIndices(actions.size)))
            .build()
    }

    private fun timeoutOf(player: StationPlayer): Long = if (player.status == PlaybackStatus.PLAYING) STALE_AFTER_MS else NO_TIMEOUT

    private fun actionsOf(player: StationPlayer): List<Notification.Action> = listOfNotNull(
        action(R.drawable.music_ic_notification_previous, R.string.music_previous, PlayerIntents.PREVIOUS)
            .takeIf { PlayerAction.PREVIOUS in player.actions },
        playPause(player),
        action(R.drawable.music_ic_notification_next, R.string.music_next, PlayerIntents.NEXT)
            .takeIf { PlayerAction.NEXT in player.actions },
    )

    private fun playPause(player: StationPlayer): Notification.Action? {
        if (PlayerAction.PLAY_PAUSE !in player.actions) return null
        val playing = player.status == PlaybackStatus.PLAYING
        val icon = if (playing) R.drawable.music_ic_notification_pause else R.drawable.music_ic_notification_play
        return action(icon, if (playing) R.string.music_pause else R.string.music_play, PlayerIntents.PLAY_PAUSE)
    }

    private fun action(icon: Int, title: Int, name: String): Notification.Action = Notification.Action.Builder(
        Icon.createWithResource(context, icon),
        context.getString(title),
        PlayerIntents.command(context, name),
    ).build()

    private fun compactIndices(count: Int): IntArray = IntArray(count.coerceAtMost(MAX_COMPACT)) { it }

    private fun ensureChannel() {
        if (manager.getNotificationChannel(CHANNEL_ID) != null) return
        val channel = NotificationChannel(CHANNEL_ID, context.getString(R.string.music_channel_name), NotificationManager.IMPORTANCE_LOW)
        channel.description = context.getString(R.string.music_channel_description)
        channel.setShowBadge(false)
        manager.createNotificationChannel(channel)
    }

    internal companion object {
        const val CHANNEL_ID = "station_player"
        const val NOTIFICATION_ID = 4101
        const val STALE_AFTER_MS = 10 * 60 * 1000L
        const val NO_TIMEOUT = 0L
        const val MAX_COMPACT = 3
    }
}
