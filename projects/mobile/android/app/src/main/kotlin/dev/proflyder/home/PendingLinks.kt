package dev.proflyder.home

import android.content.Intent
import android.os.Bundle
import androidx.core.os.BundleCompat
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
    private var pending: Intent? = null

    fun open(intent: Intent) {
        val link = Intent(intent)
        waiting.cancel()
        pending = null
        val unknownAccess = access.state.value == AppAccessState.Unknown
        if (!resolver.open(intent, navigator) && unknownAccess) openWhenReady(link)
    }

    fun restore(state: Bundle) {
        BundleCompat.getParcelable(state, KEY, Intent::class.java)?.let(::open)
    }

    fun save(state: Bundle) {
        state.putParcelable(KEY, pending)
    }

    private fun openWhenReady(link: Intent) {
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
