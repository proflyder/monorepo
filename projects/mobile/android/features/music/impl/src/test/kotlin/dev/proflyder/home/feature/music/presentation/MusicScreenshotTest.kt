package dev.proflyder.home.feature.music.presentation

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.LayoutInflater
import android.view.View
import androidx.appcompat.view.ContextThemeWrapper
import com.google.android.material.color.MaterialColors
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.feature.music.Artwork
import dev.proflyder.home.feature.music.MusicFakes
import dev.proflyder.home.feature.music.PlayerState
import dev.proflyder.home.feature.music.impl.databinding.FragmentMusicBinding
import dev.proflyder.home.feature.music.impl.databinding.ViewMiniPlayerBinding
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import dev.proflyder.home.core.designsystem.R as DesignR

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "ru-w411dp-h891dp-xxhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class MusicScreenshotTest {
    private val artwork = Artwork("a1", MusicFakes.artworkBytes())
    private val playing = PlayerState(loading = false, player = MusicFakes.playing)

    @Test
    fun playingLight() = screen("music-playing-light", musicUiState(playing, artwork, UserDrag(), 0))

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun playingDark() = screen("music-playing-dark", musicUiState(playing, artwork, UserDrag(), 0))

    @Test
    fun idleLight() = screen("music-idle-light", idle())

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun idleDark() = screen("music-idle-dark", idle())

    @Test
    fun offlineLight() = screen("music-offline-light", offline())

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun offlineDark() = screen("music-offline-dark", offline())

    @Test
    fun miniPlayerLight() = mini("music-mini-player-light")

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun miniPlayerDark() = mini("music-mini-player-dark")

    private fun idle() = musicUiState(PlayerState(loading = false, player = MusicFakes.idle), null, UserDrag(), 0)

    private fun offline() = musicUiState(playing.copy(failure = RemoteFailure.Offline("no route")), null, UserDrag(), 0)

    private fun themed() = ContextThemeWrapper(RuntimeEnvironment.getApplication(), DesignR.style.Base_Theme_Home)

    private fun screen(name: String, state: MusicUiState) {
        val binding = FragmentMusicBinding.inflate(LayoutInflater.from(themed()))
        MusicScreenView(binding).render(state)
        surface(binding.root)
        save(name, binding.root, HEIGHT_DP)
        assertEquals(state.mode == MusicMode.PLAYING, binding.musicPlayer.visibility == View.VISIBLE)
    }

    private fun mini(name: String) {
        val binding = ViewMiniPlayerBinding.inflate(LayoutInflater.from(themed()))
        val state = miniPlayerUiState(playing, artwork, "control")
        MiniPlayerBinder(binding).apply {
            render(state)
            renderArtwork(state.artwork)
        }
        surface(binding.root)
        save(name, binding.root, MINI_HEIGHT_DP)
        assertEquals(View.VISIBLE, binding.root.visibility)
    }

    private fun surface(view: View) {
        view.setBackgroundColor(MaterialColors.getColor(view, com.google.android.material.R.attr.colorSurface))
    }

    private fun save(name: String, root: View, heightDp: Int) {
        val density = root.resources.displayMetrics.density
        val width = (WIDTH_DP * density).toInt()
        val height = (heightDp * density).toInt()
        root.measure(exactly(width), exactly(height))
        root.layout(0, 0, width, height)
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        root.draw(Canvas(bitmap))
        val dir = System.getenv("TEST_UNDECLARED_OUTPUTS_DIR") ?: return
        File(dir).mkdirs()
        File(dir, "$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, PNG_QUALITY, it) }
    }

    private fun exactly(size: Int) = View.MeasureSpec.makeMeasureSpec(size, View.MeasureSpec.EXACTLY)

    private companion object {
        const val WIDTH_DP = 411
        const val HEIGHT_DP = 891
        const val MINI_HEIGHT_DP = 64
        const val PNG_QUALITY = 100
    }
}
