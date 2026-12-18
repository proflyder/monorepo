package dev.proflyder.home.feature.music.bulb

import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.MusicFakes
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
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
        val look = looks.lookOf(Artwork("a1", MusicFakes.artworkBytes()))
        assertEquals("a1", look.artwork?.version)
        assertEquals("a1", look.pixels?.version)
        assertEquals(SampledArtworkLooks.SIDE * SampledArtworkLooks.SIDE, look.pixels?.argb?.size)
    }

    @Test
    fun brokenOrMissingArtworkLeavesTheFallbackToTheCore() = runBlocking {
        assertNull(looks.lookOf(Artwork("bad", byteArrayOf(1, 2, 3))).pixels)
        assertEquals(ArtworkLook(), looks.lookOf(null))
    }
}
