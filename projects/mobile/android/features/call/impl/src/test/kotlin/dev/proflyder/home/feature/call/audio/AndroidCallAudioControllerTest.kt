package dev.proflyder.home.feature.call.audio

import android.app.Application
import android.media.AudioDeviceInfo
import android.media.AudioManager
import dev.proflyder.home.feature.call.telecom.CallTelecomBridge
import kotlinx.coroutines.test.TestScope
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.AudioDeviceInfoBuilder

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = Application::class)
internal class AndroidCallAudioControllerTest {
    private val context = RuntimeEnvironment.getApplication()
    private val manager = context.getSystemService(AudioManager::class.java)
    private val controller = AndroidCallAudioController(context, CallTelecomBridge(), TestScope().backgroundScope)

    @Before
    fun connectDevices() {
        val types = listOf(AudioDeviceInfo.TYPE_BUILTIN_EARPIECE, AudioDeviceInfo.TYPE_BUILTIN_SPEAKER)
        shadowOf(manager).setOutputDevices(types.map { AudioDeviceInfoBuilder.newBuilder().setType(it).build() })
    }

    @Test
    fun aCallAfterOneOnTheSpeakerStartsOnTheEarpiece() {
        controller.start()
        controller.select(CallAudioRoute.SPEAKER)
        assertEquals(CallAudioRoute.SPEAKER, controller.state.value.selected)
        controller.stop()

        controller.start()

        assertEquals(CallAudioRoute.EARPIECE, controller.state.value.selected)
        assertNull(manager.communicationDevice)
        controller.stop()
    }

    @Test
    fun aRouteChosenForACallThatWasNeverAnsweredIsReleased() {
        controller.refresh()
        controller.select(CallAudioRoute.SPEAKER)
        controller.stop()

        assertEquals(CallAudioRouteState(), controller.state.value)
        assertNull(manager.communicationDevice)
    }
}
