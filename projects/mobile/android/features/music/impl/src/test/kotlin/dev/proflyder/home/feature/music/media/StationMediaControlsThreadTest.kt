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
import dev.proflyder.home.feature.music.FakeCovers
import dev.proflyder.home.feature.music.MusicFakes
import dev.proflyder.home.feature.music.MusicPlayer
import dev.proflyder.home.feature.music.PlayerState
import dev.proflyder.home.feature.music.impl.R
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
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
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
    private val manager = context.getSystemService(NotificationManager::class.java)
    private val background = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
    private val failures = CopyOnWriteArrayList<Throwable>()
    private val scope = CoroutineScope(SupervisorJob() + background + CoroutineExceptionHandler { _, error -> failures += error })
    private val playing = PlayerState(loading = false, player = MusicFakes.playing)

    @After
    fun tearDown() {
        scope.cancel()
        background.close()
    }

    @Test
    fun sessionIsBuiltOnMainWhenStateArrivesFromBackgroundThread() {
        controls(FakeMusicPlayer(playing)).start()

        val posted = awaitNotification()

        assertEquals(emptyList<Throwable>(), failures.toList())
        assertNotNull(posted)
    }

    @Test
    fun startDuringAppStartIsIdempotentAndPostsOnce() {
        val controls = controls(FakeMusicPlayer(playing))
        controls.start()
        controls.start()

        assertNotNull(awaitNotification())
        assertEquals(1, shadowOf(manager).allNotifications.size)
        assertEquals(emptyList<Throwable>(), failures.toList())
    }

    @Test
    fun inactiveStateReleasesSessionAndCancelsNotification() {
        val player = FakeMusicPlayer(playing)
        controls(player).start()
        assertNotNull(awaitNotification())

        player.state.value = PlayerState(loading = false)

        assertTrue(awaitCancelled())
        assertEquals(emptyList<Throwable>(), failures.toList())
    }

    @Test
    fun pauseKeepsTheNotificationWithAPlayActionAndPlayResumes() {
        val player = FakeMusicPlayer(playing)
        controls(player).start()
        assertNotNull(awaitNotification())

        player.state.value = PlayerState(loading = false, player = MusicFakes.paused)
        assertTrue(awaitUntil { centerAction()?.title == context.getString(R.string.music_play) })
        assertEquals(0L, posted()?.timeoutAfter)

        player.state.value = playing
        assertTrue(awaitUntil { centerAction()?.title == context.getString(R.string.music_pause) })
        assertEquals(emptyList<Throwable>(), failures.toList())
    }

    @Test
    fun aPollThatOnlyAdvancesThePositionRepublishesNothing() {
        val player = FakeMusicPlayer(playing)
        controls(player).start()
        val first = checkNotNull(awaitNotification())

        player.state.value = polled(afterSeconds = 1, positionMs = MusicFakes.playing.positionMs + 1_200)
        assertFalse(awaitUntil(QUIET_ATTEMPTS) { posted() !== first })

        player.state.value = polled(afterSeconds = 2, positionMs = 5_000)
        assertTrue(awaitUntil { posted() !== first })
    }

    @Test
    fun aLongTrackKeepsTheNotificationAlive() {
        val old = MediaSnapshot(playing, null)
        val step = MediaSnapshot.REPUBLISH_NANOS / NANOS
        fun after(seconds: Long) = MediaSnapshot(polled(seconds, MusicFakes.playing.positionMs + seconds * 1_000), null)

        assertTrue(step * 1_000 < PlayerNotification.STALE_AFTER_MS)
        assertTrue(old.covers(after(60)))
        assertFalse(old.covers(after(step)))
    }

    @Test
    fun ownerRenderFromThreadWithoutLooperRunsOnMain() {
        val owner = MediaSessionOwner(context, GrantedPermission, IntentToken(context), {})

        val error = onPlainThread { owner.render(MediaSnapshot(playing, null)) }
        shadowOf(Looper.getMainLooper()).idle()

        assertNull(error)
        assertTrue(owner.active)
        assertNotNull(shadowOf(manager).getNotification(PlayerNotification.NOTIFICATION_ID))
    }

    @Test
    fun sessionRefusesToBeBuiltOffMain() {
        val error = onPlainThread { StationSession(context, MainThread()) {} }

        assertTrue(error is IllegalStateException)
    }

    @Test
    fun ownerStopFromBackgroundClearsSession() {
        val owner = MediaSessionOwner(context, GrantedPermission, IntentToken(context), {})
        owner.render(MediaSnapshot(playing, null))

        onPlainThread(owner::stop)
        shadowOf(Looper.getMainLooper()).idle()

        assertFalse(owner.active)
        assertNull(shadowOf(manager).getNotification(PlayerNotification.NOTIFICATION_ID))
    }

    private fun controls(player: MusicPlayer) =
        StationMediaControls(context, player, FakeCovers(), GrantedPermission, IntentToken(context), scope, Dispatchers.Main.immediate)

    private fun onPlainThread(block: () -> Unit): Throwable? {
        var error: Throwable? = null
        val thread = Thread { error = runCatching(block).exceptionOrNull() }
        thread.start()
        thread.join()
        return error
    }

    private fun awaitNotification(): Notification? =
        awaitUntil { shadowOf(manager).getNotification(PlayerNotification.NOTIFICATION_ID) != null }
            .let { shadowOf(manager).getNotification(PlayerNotification.NOTIFICATION_ID) }

    private fun posted(): Notification? = shadowOf(manager).getNotification(PlayerNotification.NOTIFICATION_ID)

    private fun centerAction(): Notification.Action? = posted()?.actions?.getOrNull(1)

    private fun awaitCancelled(): Boolean =
        awaitUntil { shadowOf(manager).getNotification(PlayerNotification.NOTIFICATION_ID) == null }

    private fun polled(afterSeconds: Long, positionMs: Long) =
        PlayerState(loading = false, player = MusicFakes.playing.copy(positionMs = positionMs), anchoredAtNanos = afterSeconds * NANOS)

    private fun awaitUntil(attempts: Int = ATTEMPTS, condition: () -> Boolean): Boolean =
        generateSequence { poll(condition) }.take(attempts).any { it }

    private fun poll(condition: () -> Boolean): Boolean {
        shadowOf(Looper.getMainLooper()).idle()
        val done = condition() || failures.isNotEmpty()
        if (!done) Thread.sleep(POLL_MS)
        return done
    }

    private object GrantedPermission : NotificationPermission {
        override fun granted(): Boolean = true
    }

    private class FakeMusicPlayer(initial: PlayerState) : MusicPlayer {
        override val state = MutableStateFlow(initial)
        override val artwork: StateFlow<Artwork?> = MutableStateFlow(null)

        override fun refresh() = Unit

        override suspend fun send(command: PlayerCommand): Outcome<Unit> = Outcome.Success(Unit)
    }

    private companion object {
        const val ATTEMPTS = 200
        const val QUIET_ATTEMPTS = 30
        const val NANOS = 1_000_000_000L
        const val POLL_MS = 10L
    }
}
