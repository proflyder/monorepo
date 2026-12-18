package dev.proflyder.home.feature.music.media

import android.content.Context
import android.graphics.Bitmap
import android.media.MediaMetadata
import android.media.VolumeProvider
import android.os.Handler
import android.os.Looper
import android.media.session.MediaSession
import android.media.session.PlaybackState
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.PlayerAction
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.model.StationPlayer
import dev.proflyder.home.feature.music.PlayerState

internal class StationSession(
    context: Context,
    private val send: (PlayerCommand) -> Unit,
) {
    private val volume = StationVolume(send)
    val session: MediaSession = MediaSession(context, SESSION_TAG).apply {
        setCallback(Callback(), Handler(Looper.getMainLooper()))
        setPlaybackToRemote(volume)
        isActive = true
    }

    fun render(state: PlayerState, player: StationPlayer, artwork: Bitmap?) {
        session.setMetadata(metadataOf(player, artwork))
        session.setPlaybackState(playbackOf(state, player))
        volume.currentVolume = player.volume
    }

    fun release() {
        session.isActive = false
        session.release()
    }

    private fun metadataOf(player: StationPlayer, artwork: Bitmap?): MediaMetadata = MediaMetadata.Builder()
        .putString(MediaMetadata.METADATA_KEY_TITLE, player.title)
        .putString(MediaMetadata.METADATA_KEY_ARTIST, player.artist)
        .putString(MediaMetadata.METADATA_KEY_ALBUM, player.album)
        .putLong(MediaMetadata.METADATA_KEY_DURATION, player.durationMs)
        .putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, artwork)
        .build()

    private fun playbackOf(state: PlayerState, player: StationPlayer): PlaybackState {
        val playing = player.status == PlaybackStatus.PLAYING
        return PlaybackState.Builder()
            .setActions(actionsOf(player.actions))
            .setState(
                if (playing) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED,
                player.positionMs,
                if (playing) 1f else 0f,
                state.anchoredAtNanos / NANOS_PER_MILLI,
            )
            .build()
    }

    private fun actionsOf(actions: Set<PlayerAction>): Long = actions.sumOf(::sessionAction)

    private fun sessionAction(action: PlayerAction): Long = when (action) {
        PlayerAction.PLAY_PAUSE -> PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE
        PlayerAction.NEXT -> PlaybackState.ACTION_SKIP_TO_NEXT
        PlayerAction.PREVIOUS -> PlaybackState.ACTION_SKIP_TO_PREVIOUS
        PlayerAction.SEEK -> PlaybackState.ACTION_SEEK_TO
        PlayerAction.VOLUME, PlayerAction.MUTE -> 0L
    }

    private inner class Callback : MediaSession.Callback() {
        override fun onPlay() = send(PlayerCommand.Play)

        override fun onPause() = send(PlayerCommand.Pause)

        override fun onSkipToNext() = send(PlayerCommand.Next)

        override fun onSkipToPrevious() = send(PlayerCommand.Previous)

        override fun onSeekTo(pos: Long) = send(PlayerCommand.Seek(pos))
    }

    private companion object {
        const val SESSION_TAG = "station"
        const val NANOS_PER_MILLI = 1_000_000L
    }
}

internal class StationVolume(private val send: (PlayerCommand) -> Unit) :
    VolumeProvider(VOLUME_CONTROL_ABSOLUTE, MAX_LEVEL, 0) {
    override fun onSetVolumeTo(volume: Int) = change(volume)

    override fun onAdjustVolume(direction: Int) = change(currentVolume + direction * STEP)

    private fun change(level: Int) {
        val next = level.coerceIn(0, MAX_LEVEL)
        currentVolume = next
        send(PlayerCommand.Volume(next))
    }

    private companion object {
        const val MAX_LEVEL = 100
        const val STEP = 5
    }
}
