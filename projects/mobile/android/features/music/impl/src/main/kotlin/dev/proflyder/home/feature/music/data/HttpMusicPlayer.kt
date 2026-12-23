package dev.proflyder.home.feature.music.data

import dev.proflyder.home.core.access.AppAccessSource
import dev.proflyder.home.core.access.allows
import dev.proflyder.home.core.model.AppModule
import dev.proflyder.home.core.model.Clock
import dev.proflyder.home.core.network.PlayerClient
import dev.proflyder.home.core.runtime.AppForeground
import dev.proflyder.home.feature.music.MusicPlayer
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.map

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class HttpMusicPlayer(
    client: PlayerClient,
    foreground: AppForeground,
    access: AppAccessSource,
    clock: Clock,
    scope: CoroutineScope,
) : MusicPlayer by PollingMusicPlayer(
    client = client,
    foreground = foreground.state.map { it.foreground },
    allowed = access.state.map { it.allows(AppModule.HOME) },
    clock = clock,
    scope = scope,
)
