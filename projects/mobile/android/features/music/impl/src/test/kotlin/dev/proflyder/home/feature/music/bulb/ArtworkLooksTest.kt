package dev.proflyder.home.feature.music.bulb

import dev.proflyder.home.feature.music.MusicFakes
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ArtworkLooksTest {
    private val looks = SampledArtworkLooks(Dispatchers.Unconfined)

    @Test
    fun artworkIsSampledForTheCorePalette() = runBlocking {
        val look = looks.lookOf(MusicFakes.cover())
        assertEquals("a1", look.cover?.version)
        assertEquals("a1", look.pixels?.version)
        assertEquals(SampledArtworkLooks.SIDE * SampledArtworkLooks.SIDE, look.pixels?.argb?.size)
    }

    @Test
    fun missingArtworkLeavesTheFallbackToTheCore() = runBlocking {
        assertEquals(ArtworkLook(), looks.lookOf(null))
    }
}
