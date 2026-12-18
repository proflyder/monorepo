package dev.proflyder.home.feature.music

import androidx.fragment.app.Fragment
import dev.proflyder.home.core.model.AppModule
import dev.proflyder.home.core.navigation.Destination
import dev.proflyder.home.core.navigation.FeatureEntry
import dev.proflyder.home.feature.music.impl.R
import dev.proflyder.home.feature.music.presentation.MusicFragment
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject

internal object MusicDestination : Destination {
    override val featureId: String = MusicFeatureEntry.ID
    override val route: String = "music/player"
}

@ContributesIntoSet(AppScope::class)
@Inject
class MusicFeatureEntry : FeatureEntry {
    override val id: String = ID
    override val order: Int = 1
    override val module: AppModule = AppModule.HOME
    override val titleRes: Int = R.string.music_title
    override val iconRes: Int = R.drawable.music_ic_tab
    override val rootDestination: Destination = MusicDestination

    override fun createFragment(destination: Destination): Fragment = MusicFragment()

    companion object {
        const val ID = "music"
    }
}
