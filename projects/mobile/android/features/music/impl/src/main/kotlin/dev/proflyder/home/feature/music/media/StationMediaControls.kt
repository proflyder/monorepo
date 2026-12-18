package dev.proflyder.home.feature.music.media

import android.content.Context
import android.graphics.Bitmap
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.core.runtime.MainDispatcher
import dev.proflyder.home.core.ui.NotificationPermission
import dev.proflyder.home.feature.music.MusicPlayer
import dev.proflyder.home.feature.music.PlayerState
import dev.proflyder.home.feature.music.presentation.decodeArtwork
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import dev.zacsweers.metro.binding
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.launch
import kotlinx.coroutines.plus

@SingleIn(AppScope::class)
@ContributesIntoSet(AppScope::class, binding = binding<AppStartable>())
@Inject
class StationMediaControls(
    private val context: Context,
    private val player: MusicPlayer,
    private val permission: NotificationPermission,
    private val token: IntentToken,
    private val scope: CoroutineScope,
    @MainDispatcher private val main: CoroutineDispatcher,
) : AppStartable {
    private val notification by lazy { PlayerNotification(context) }
    private var session: StationSession? = null

    override fun start() {
        val decoded = player.artwork.map { artwork -> artwork?.let(::decodeArtwork) }
        combine(player.state, decoded, ::Snapshot)
            .distinctUntilChanged()
            .flowOn(Dispatchers.Default)
            .onEach(::render)
            .launchIn(scope + main)
    }

    private fun render(snapshot: Snapshot) {
        val player = snapshot.state.player?.takeIf { snapshot.state.active } ?: return stop()
        val active = session ?: StationSession(context, ::send).also { session = it }
        active.render(snapshot.state, player, snapshot.artwork)
        if (permission.granted()) notification.show(active.session.sessionToken, player, snapshot.artwork, token.current())
    }

    private fun stop() {
        session?.release()
        session = null
        notification.cancel()
    }

    private fun send(command: PlayerCommand) {
        scope.launch { player.send(command) }
    }

    private data class Snapshot(val state: PlayerState, val artwork: Bitmap?)
}
