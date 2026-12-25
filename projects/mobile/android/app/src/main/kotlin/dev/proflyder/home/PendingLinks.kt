package dev.proflyder.home

import android.content.Intent
import android.os.Bundle
import dev.proflyder.home.core.access.AppAccessSource
import dev.proflyder.home.core.access.AppAccessState
import dev.proflyder.home.core.navigation.DeepLinkResolver
import dev.proflyder.home.core.navigation.Navigator
import dev.proflyder.home.core.presentation.LatestLauncher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.first

internal class PendingLinks(
    private val resolver: DeepLinkResolver,
    private val access: AppAccessSource,
    private val navigator: Navigator,
    scope: CoroutineScope,
) {
    private val waiting = LatestLauncher(scope)
    private var pending: String? = null

    fun open(intent: Intent) {
        val link = resolver.take(intent)
        waiting.cancel()
        pending = null
        link?.let(::openNowOrWhenReady)
    }

    fun restore(state: Bundle) {
        state.getString(KEY)?.let(::openNowOrWhenReady)
    }

    fun save(state: Bundle) {
        state.putString(KEY, pending)
    }

    private fun openNowOrWhenReady(link: String) {
        val unknownAccess = access.state.value == AppAccessState.Unknown
        if (!resolver.open(link, navigator) && unknownAccess) openWhenReady(link)
    }

    private fun openWhenReady(link: String) {
        pending = link
        waiting.launch {
            access.state.first { it is AppAccessState.Ready }
            pending = null
            resolver.open(link, navigator)
        }
    }

    private companion object {
        const val KEY = "pending_link"
    }
}
