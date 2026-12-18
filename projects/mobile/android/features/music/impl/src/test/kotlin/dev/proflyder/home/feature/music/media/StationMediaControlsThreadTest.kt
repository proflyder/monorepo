package dev.proflyder.home.feature.music.media

import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import android.os.Looper
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.core.ui.NotificationPermission
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.MusicFakes
import dev.proflyder.home.feature.music.MusicPlayer
import dev.proflyder.home.feature.music.PlayerState
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class StationMediaControlsThreadTest {
    private val context: Context = RuntimeEnvironment.getApplication()
    private val background = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
    private val failures = CopyOnWriteArrayList<Throwable>()
    private val scope = CoroutineScope(SupervisorJob() + background + CoroutineExceptionHandler { _, error -> failures += error })

    @After
    fun tearDown() {
        scope.cancel()
        background.close()
    }

    @Test
    fun sessionIsBuiltOnMainWhenStateArrivesFromBackgroundThread() {
        val player = FakeMusicPlayer(PlayerState(loading = false, player = MusicFakes.playing))
        StationMediaControls(context, player, GrantedPermission, IntentToken(context), scope, Dispatchers.Main).start()

        val manager = context.getSystemService(NotificationManager::class.java)
        val posted = awaitNotification(manager)

        assertEquals(emptyList<Throwable>(), failures.toList())
        assertNotNull(posted)
    }

    private fun awaitNotification(manager: NotificationManager): Notification? =
        generateSequence { poll(manager) }.take(ATTEMPTS).firstOrNull { it.done }?.notification

    private fun poll(manager: NotificationManager): Poll {
        shadowOf(Looper.getMainLooper()).idle()
        val found = shadowOf(manager).getNotification(PlayerNotification.NOTIFICATION_ID)
        if (found == null && failures.isEmpty()) Thread.sleep(POLL_MS)
        return Poll(found, found != null || failures.isNotEmpty())
    }

    private data class Poll(val notification: Notification?, val done: Boolean)

    private object GrantedPermission : NotificationPermission {
        override fun granted(): Boolean = true
    }

    private class FakeMusicPlayer(initial: PlayerState) : MusicPlayer {
        override val state: StateFlow<PlayerState> = MutableStateFlow(initial)
        override val artwork: StateFlow<Artwork?> = MutableStateFlow(null)

        override fun refresh() = Unit

        override suspend fun send(command: PlayerCommand): Outcome<Unit> = Outcome.Success(Unit)
    }

    private companion object {
        const val ATTEMPTS = 200
        const val POLL_MS = 10L
    }
}
