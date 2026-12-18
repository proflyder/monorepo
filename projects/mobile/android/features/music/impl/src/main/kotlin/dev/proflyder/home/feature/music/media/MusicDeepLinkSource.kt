package dev.proflyder.home.feature.music.media

import android.content.Intent
import dev.proflyder.home.core.navigation.DeepLinkSource
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.feature.music.MusicFeatureEntry
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding

@ContributesIntoSet(AppScope::class, binding = binding<DeepLinkSource>())
@Inject
class MusicDeepLinkSource(private val token: IntentToken) : DeepLinkSource {
    override fun take(intent: Intent): String? {
        val candidate = intent.getStringExtra(PlayerIntents.EXTRA_OPEN_MUSIC_TOKEN) ?: return null
        intent.removeExtra(PlayerIntents.EXTRA_OPEN_MUSIC_TOKEN)
        return MusicFeatureEntry.ID.takeIf { token.matches(candidate) }
    }
}
