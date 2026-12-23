package dev.proflyder.home.feature.music.presentation

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.Gravity
import android.view.LayoutInflater
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import androidx.appcompat.view.ContextThemeWrapper
import com.google.android.material.appbar.MaterialToolbar
import com.google.android.material.bottomnavigation.BottomNavigationView
import com.google.android.material.color.MaterialColors
import dev.proflyder.home.core.model.ConnectCode
import dev.proflyder.home.core.model.PlaybackStatus
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.feature.music.MusicFakes
import dev.proflyder.home.feature.music.PlayerState
import dev.proflyder.home.feature.music.bulb.ArtworkLook
import dev.proflyder.home.feature.music.bulb.MotionFrames
import dev.proflyder.home.feature.music.bulb.SampledArtworkLooks
import dev.proflyder.home.feature.music.bulb.bulbHeroIn
import dev.proflyder.home.feature.music.impl.R
import dev.proflyder.home.feature.music.impl.databinding.FragmentMusicBinding
import dev.proflyder.home.feature.music.impl.databinding.ViewMiniPlayerBinding
import dev.proflyder.home.feature.music.impl.databinding.ViewPlayerOverlayBinding
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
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
    private val cover = MusicFakes.cover()
    private val playing = PlayerState(loading = false, player = MusicFakes.playing)
    private val paused = PlayerState(loading = false, player = MusicFakes.paused)

    @Test
    fun collapsedLight() = scaffold("music-collapsed-light", playing(PlayerSheet.COLLAPSED))

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun collapsedDark() = scaffold("music-collapsed-dark", playing(PlayerSheet.COLLAPSED))

    @Test
    fun expandedLight() = scaffold("music-expanded-light", playing(PlayerSheet.EXPANDED))

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun expandedDark() = scaffold("music-expanded-dark", playing(PlayerSheet.EXPANDED))

    @Test
    fun otherTabLight() = scaffold("music-other-tab-light", playing(PlayerSheet.COLLAPSED), OTHER_TAB)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun otherTabDark() = scaffold("music-other-tab-dark", playing(PlayerSheet.COLLAPSED), OTHER_TAB)

    @Test
    fun notConfiguredLight() = screen("music-not-configured-light", notConfigured())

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

    @Test
    fun pausedMiniPlayerLight() = scaffold("music-paused-mini-light", playing(PlayerSheet.COLLAPSED, paused), OTHER_TAB, paused)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun pausedMiniPlayerDark() = scaffold("music-paused-mini-dark", playing(PlayerSheet.COLLAPSED, paused), OTHER_TAB, paused)

    @Test
    fun pausedFullPlayerLight() = scaffold("music-paused-full-light", playing(PlayerSheet.EXPANDED, paused), MUSIC_TAB, paused)

    @Test
    @Config(qualifiers = "ru-w411dp-h891dp-night-xxhdpi")
    fun pausedFullPlayerDark() = scaffold("music-paused-full-dark", playing(PlayerSheet.EXPANDED, paused), MUSIC_TAB, paused)

    private fun playing(sheet: PlayerSheet, source: PlayerState = playing): MusicUiState {
        val look = runBlocking { SampledArtworkLooks(Dispatchers.Unconfined).lookOf(cover) }
        return musicUiState(source, look, UserDrag(), sheet, 0)
    }

    private fun notConfigured() =
        withoutCover(PlayerState(loading = false, failure = RemoteFailure.Server(HTTP_NOT_FOUND, ConnectCode.UNKNOWN, "404 page not found")))

    private fun idle() = withoutCover(PlayerState(loading = false, player = MusicFakes.idle))

    private fun offline() = withoutCover(playing.copy(failure = RemoteFailure.Offline("no route")))

    private fun withoutCover(state: PlayerState) = musicUiState(state, ArtworkLook(), UserDrag(), PlayerSheet.COLLAPSED, 0)

    private fun themed() = ContextThemeWrapper(RuntimeEnvironment.getApplication(), DesignR.style.Base_Theme_Home)

    private fun fragment(state: MusicUiState): FragmentMusicBinding {
        val binding = FragmentMusicBinding.inflate(LayoutInflater.from(themed()))
        val background = MaterialColors.getColor(binding.root, com.google.android.material.R.attr.colorSurface)
        bulbHeroIn(binding.musicBulb, binding.musicBulbPoster, background, MotionFrames()).show(state.bulb)
        MusicScreenView(binding).render(state)
        return binding
    }

    private fun screen(name: String, state: MusicUiState) {
        val binding = fragment(state)
        surface(binding.root)
        save(name, binding.root)
        assertEquals(state.mode == MusicMode.PLAYING, binding.musicBulb.visibility == View.VISIBLE)
        assertEquals(state.mode != MusicMode.PLAYING && state.mode != MusicMode.LOADING, binding.musicMessage.visibility == View.VISIBLE)
    }

    private fun scaffold(name: String, state: MusicUiState, tab: String = MUSIC_TAB, source: PlayerState = playing) {
        val context = themed()
        val onMusic = tab == MUSIC_TAB
        val toolbar = MaterialToolbar(context).apply { if (onMusic) setTitle(R.string.music_title) }
        val screen = fragment(state)
        val content: View = if (onMusic) screen.root else FrameLayout(context)
        val mini = ViewMiniPlayerBinding.inflate(LayoutInflater.from(context))
        val miniState = miniPlayerUiState(source, cover, tab, state.sheet)
        MiniPlayerBinder(mini).apply {
            render(miniState)
            renderCover(miniState.cover)
        }
        val nav = BottomNavigationView(context).apply {
            repeat(NAV_ITEMS) { menu.add(0, it, it, R.string.music_title).setIcon(R.drawable.music_ic_note) }
            if (!onMusic) selectedItemId = 1
        }
        val chrome = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            addView(toolbar)
            addView(content, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
            addView(mini.root)
            addView(nav)
        }
        val overlay = ViewPlayerOverlayBinding.inflate(LayoutInflater.from(context))
        FullPlayerView(overlay).render(state)
        val root = FrameLayout(context).apply {
            addView(chrome)
            addView(overlay.root, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT, Gravity.TOP))
        }
        surface(root)
        save(name, root)
        val expanded = state.sheet == PlayerSheet.EXPANDED
        assertEquals(source.player?.status == PlaybackStatus.PLAYING, miniState.playing)
        assertEquals(expanded, overlay.root.visibility == View.VISIBLE)
        assertEquals(!expanded || !onMusic, mini.root.visibility == View.VISIBLE)
        if (onMusic) assertEquals(View.VISIBLE, screen.musicBulb.visibility)
        if (onMusic && !expanded) assertTrue(mini.root.top >= screen.musicBulb.bottom)
        if (!onMusic) assertTrue(mini.root.bottom <= nav.top)
        if (expanded) assertCovers(overlay.playerSheet, toolbar, nav)
    }

    private fun assertCovers(sheet: View, vararg covered: View) {
        val sheetBounds = sheet.boundsInRoot()
        covered.forEach { view ->
            val bounds = view.boundsInRoot()
            assertTrue("$bounds under $sheetBounds", sheetBounds.contains(bounds))
        }
    }

    private fun View.boundsInRoot(): android.graphics.Rect {
        val origin = IntArray(2)
        generateSequence(this) { it.parent as? View }.forEach {
            origin[0] += it.left
            origin[1] += it.top + it.translationY.toInt()
        }
        return android.graphics.Rect(origin[0], origin[1], origin[0] + width, origin[1] + height)
    }

    private fun mini(name: String) {
        val binding = ViewMiniPlayerBinding.inflate(LayoutInflater.from(themed()))
        val state = miniPlayerUiState(playing, cover, "control")
        MiniPlayerBinder(binding).apply {
            render(state)
            renderCover(state.cover)
        }
        surface(binding.root)
        save(name, binding.root, MINI_HEIGHT_DP)
        assertEquals(View.VISIBLE, binding.root.visibility)
    }

    private fun surface(view: View) {
        view.setBackgroundColor(MaterialColors.getColor(view, com.google.android.material.R.attr.colorSurface))
    }

    private fun save(name: String, root: View, heightDp: Int = HEIGHT_DP) {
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
        const val HTTP_NOT_FOUND = 404
        const val NAV_ITEMS = 3
        const val MUSIC_TAB = "music"
        const val OTHER_TAB = "control"
    }
}
