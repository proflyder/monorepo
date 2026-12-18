package dev.proflyder.home.feature.music.media

import android.content.Context
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.core.ui.NotificationPermission

internal class MediaSessionOwner(
    private val context: Context,
    private val permission: NotificationPermission,
    private val token: IntentToken,
    private val send: (PlayerCommand) -> Unit,
    private val main: MainThread = MainThread(),
) {
    private val notification by lazy { PlayerNotification(context) }
    private var session: StationSession? = null

    val active: Boolean get() = session != null

    fun render(snapshot: MediaSnapshot) = main.run { renderOnMain(snapshot) }

    fun stop() = main.run(::stopOnMain)

    private fun renderOnMain(snapshot: MediaSnapshot) {
        val player = snapshot.visiblePlayer ?: return stopOnMain()
        val current = session ?: open()
        current.render(snapshot.state, player, snapshot.artwork)
        if (permission.granted()) notification.show(current.token, player, snapshot.artwork, token.current())
    }

    private fun open(): StationSession = StationSession(context, main, send).also { session = it }

    private fun stopOnMain() {
        session?.release()
        session = null
        notification.cancel()
    }
}
