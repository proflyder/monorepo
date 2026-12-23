package dev.proflyder.home.feature.music.data

import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.PlayerCommand
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.MusicFakes
import dev.proflyder.home.feature.music.MusicPlayer
import dev.proflyder.home.feature.music.PlayerState
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class DecodedCoversTest {
    @Test
    fun artworkIsDecodedAndABrokenImageHasNoCover() = runTest(UnconfinedTestDispatcher()) {
        val player = ArtworkPlayer()
        val covers = DecodedCovers(player, backgroundScope, UnconfinedTestDispatcher(testScheduler))
        player.artwork.value = Artwork("a1", MusicFakes.artworkBytes())
        assertEquals("a1", covers.current.value?.version)
        assertTrue(checkNotNull(covers.current.value).image.width > 0)
        player.artwork.value = Artwork("a2", byteArrayOf(1, 2, 3))
        assertNull(covers.current.value)
    }

    private class ArtworkPlayer : MusicPlayer {
        override val state = MutableStateFlow(PlayerState())
        override val artwork = MutableStateFlow<Artwork?>(null)

        override fun refresh() = Unit

        override suspend fun send(command: PlayerCommand): Outcome<Unit> = Outcome.Success(Unit)
    }
}
