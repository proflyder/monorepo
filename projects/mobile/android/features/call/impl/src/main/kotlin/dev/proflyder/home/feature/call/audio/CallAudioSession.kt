package dev.proflyder.home.feature.call.audio

import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.feature.call.CallController
import dev.proflyder.home.feature.call.CallPhase
import dev.proflyder.home.feature.call.CallSnapshot
import dev.zacsweers.metro.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

@Inject
internal class CallAudioSession(
    private val controller: CallController,
    private val audio: CallAudioController,
    private val scope: CoroutineScope,
) : AppStartable {
    override fun start() {
        scope.launch {
            controller.state
                .map(::soundOf)
                .distinctUntilChanged()
                .collect(::route)
        }
    }

    private fun soundOf(call: CallSnapshot): CallSound = when {
        call.phase == CallPhase.ACTIVE -> CallSound.PLAYING
        call.isLive -> CallSound.WAITING
        else -> CallSound.OVER
    }

    private fun route(sound: CallSound) = when (sound) {
        CallSound.PLAYING -> audio.start()
        CallSound.WAITING -> Unit
        CallSound.OVER -> audio.stop()
    }

    private enum class CallSound { WAITING, PLAYING, OVER }
}
