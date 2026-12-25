package dev.proflyder.home.feature.nodes.enrol

import android.content.Intent
import dev.proflyder.home.core.navigation.DeepLinkSource
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

@SingleIn(AppScope::class)
@Inject
internal class InviteInbox {
    private val mutable = MutableStateFlow<String?>(null)

    val invite: StateFlow<String?> = mutable.asStateFlow()

    fun put(text: String) {
        mutable.value = text
    }

    fun clear() {
        mutable.value = null
    }
}

@Inject
internal class InviteLinkSource(private val inbox: InviteInbox) : DeepLinkSource {
    override fun take(intent: Intent): String? {
        val link = intent.data?.takeIf { it.scheme == SCHEME } ?: return null
        intent.data = null
        val text = link.toString()
        if (text.length > MAX_CHARS) return null
        inbox.put(text)
        return NodesRoutes.ENROL
    }

    private companion object {
        const val SCHEME = "agenthub1"
        const val MAX_CHARS = 1024
    }
}
