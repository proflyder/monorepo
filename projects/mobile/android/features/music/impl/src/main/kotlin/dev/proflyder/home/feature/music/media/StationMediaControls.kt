package dev.proflyder.home.feature.music.media

import android.content.Context
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.core.runtime.MainDispatcher
import dev.proflyder.home.core.ui.NotificationPermission
import dev.proflyder.home.feature.music.MusicPlayer
import dev.proflyder.home.feature.music.data.Covers
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import dev.zacsweers.metro.binding
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.launch

@SingleIn(AppScope::class)
@ContributesIntoSet(AppScope::class, binding = binding<AppStartable>())
@Inject
class StationMediaControls internal constructor(
    context: Context,
    private val player: MusicPlayer,
    private val covers: Covers,
    permission: NotificationPermission,
    token: IntentToken,
    private val scope: CoroutineScope,
    @MainDispatcher private val main: CoroutineDispatcher,
) : AppStartable {
    private val owner = MediaSessionOwner(context, permission, token, ::send)
    private var job: Job? = null

    override fun start() {
        if (job?.isActive == true) return
        job = scope.launch(main) { snapshots().collect(owner::render) }
    }

    fun stop() {
        job?.cancel()
        job = null
        owner.stop()
    }

    private fun snapshots(): Flow<MediaSnapshot> = combine(player.state, covers.current) { state, cover -> MediaSnapshot(state, cover?.image) }
        .distinctUntilChanged(MediaSnapshot::covers)
        .flowOn(Dispatchers.Default)

    private fun send(command: PlayerCommand) {
        scope.launch { player.send(command) }
    }
}
