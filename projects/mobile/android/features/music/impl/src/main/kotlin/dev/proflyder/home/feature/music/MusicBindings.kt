package dev.proflyder.home.feature.music

import dev.proflyder.home.feature.music.data.Covers
import dev.proflyder.home.feature.music.data.DecodedCovers
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.BindingContainer
import dev.zacsweers.metro.Binds
import dev.zacsweers.metro.ContributesTo

@ContributesTo(AppScope::class)
@BindingContainer
abstract class MusicBindings {
    @Binds
    internal abstract fun covers(impl: DecodedCovers): Covers
}
