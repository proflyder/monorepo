package dev.proflyder.home.feature.music.media

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import dev.proflyder.home.core.model.PlayerCommand

internal object PlayerIntents {
    const val EXTRA_OPEN_MUSIC_TOKEN = "dev.proflyder.home.music.OPEN_TOKEN"
    private const val ACTION_PREFIX = "dev.proflyder.home.music."
    private const val REQUEST_OPEN = 4100

    private val commands = mapOf(
        "PLAY_PAUSE" to PlayerCommand.PlayPause,
        "NEXT" to PlayerCommand.Next,
        "PREVIOUS" to PlayerCommand.Previous,
    )

    fun commandOf(intent: Intent?): PlayerCommand? = intent?.action?.removePrefix(ACTION_PREFIX)?.let(commands::get)

    fun command(context: Context, name: String): PendingIntent {
        val intent = Intent(context, PlayerActionReceiver::class.java).setAction(ACTION_PREFIX + name)
        return PendingIntent.getBroadcast(context, name.hashCode(), intent, PendingIntent.FLAG_IMMUTABLE)
    }

    fun open(context: Context, token: String): PendingIntent? {
        val launch = context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return null
        launch.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        launch.putExtra(EXTRA_OPEN_MUSIC_TOKEN, token)
        return PendingIntent.getActivity(
            context,
            REQUEST_OPEN,
            launch,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }

    const val PLAY_PAUSE = "PLAY_PAUSE"
    const val NEXT = "NEXT"
    const val PREVIOUS = "PREVIOUS"
}
