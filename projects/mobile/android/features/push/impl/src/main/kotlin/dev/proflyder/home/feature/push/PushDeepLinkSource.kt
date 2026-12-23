package dev.proflyder.home.feature.push

import android.content.Intent
import dev.proflyder.home.core.navigation.DeepLinkSource
import dev.proflyder.home.core.runtime.IntentToken
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding

@ContributesIntoSet(AppScope::class, binding = binding<DeepLinkSource>())
@Inject
class PushDeepLinkSource(private val token: IntentToken) : DeepLinkSource {
    override fun take(intent: Intent): String? {
        val authorized = token.matches(intent.getStringExtra(PushIntents.EXTRA_DEEP_LINK_TOKEN))
        val route = intent.getStringExtra(PushIntents.EXTRA_DEEP_LINK)
        intent.removeExtra(PushIntents.EXTRA_DEEP_LINK)
        intent.removeExtra(PushIntents.EXTRA_DEEP_LINK_TOKEN)
        if (!authorized) return null
        return route?.let { PushDeepLink.parse("${PushDeepLink.SCHEME}://$it") }?.route
    }
}
