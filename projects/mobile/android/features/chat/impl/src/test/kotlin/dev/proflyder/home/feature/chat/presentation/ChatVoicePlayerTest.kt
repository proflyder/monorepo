package dev.proflyder.home.feature.chat.presentation

import kotlinx.coroutines.test.TestScope
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowMediaPlayer
import org.robolectric.shadows.util.DataSource
import java.io.IOException

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ChatVoicePlayerTest {
    @Test
    fun aBrokenRecordingIsReportedInsteadOfThrown() {
        ShadowMediaPlayer.addException(DataSource.toDataSource("/broken.wav"), IOException("damaged"))
        val player = ChatVoicePlayer()
        assertEquals(false, player.toggle(TestScope(), "a-1", "/broken.wav"))
        assertNull(player.playback.value)
    }
}
