package dev.proflyder.home.feature.control.presentation

import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.navigation.AppChromeState
import dev.proflyder.home.feature.control.VoiceProfileState
import dev.proflyder.home.feature.control.VoiceProfileSwitch
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ProfileWhileShownTest {
    private class FakeSwitch : VoiceProfileSwitch {
        override val profile = MutableStateFlow<VoiceProfileState?>(VoiceProfileState(work = true, available = true))

        override suspend fun setWork(work: Boolean): Outcome<Unit> = Outcome.Success(Unit)
    }

    @Test
    fun theProfileIsCollectedOnlyOnTheControlTab() = runTest {
        val switch = FakeSwitch()
        val chrome = MutableStateFlow(chrome("control"))
        val shown = mutableListOf<VoiceProfileState?>()
        backgroundScope.launch { profileWhileShown(switch, chrome).collect(shown::add) }
        runCurrent()
        assertEquals(1, switch.profile.subscriptionCount.value)
        chrome.value = chrome("chat")
        runCurrent()
        assertEquals(0, switch.profile.subscriptionCount.value)
        assertEquals(listOf(switch.profile.value, null), shown)
    }

    private fun chrome(tab: String) = AppChromeState(tabId = tab, titleRes = 0, canGoBack = false, overlay = false)
}
