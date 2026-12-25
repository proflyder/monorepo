package dev.proflyder.home.feature.secrets

import android.os.Build
import dev.proflyder.home.core.devicekey.PromptDecline
import dev.proflyder.home.feature.secrets.impl.R
import dev.proflyder.home.feature.secrets.presentation.unlockPrompt
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.util.ReflectionHelpers

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class UnlockPromptTest {
    private val context = RuntimeEnvironment.getApplication()
    private val decline = PromptDecline({ it.run() }) {}
    private val platform = Build.VERSION.SDK_INT

    @After
    fun tearDown() = onApi(platform)

    @Test
    fun theUnlockPromptOffersTheScreenLockOnAndroidNine() {
        onApi(Build.VERSION_CODES.P)
        assertEquals(context.getString(R.string.secrets_use_screen_lock), unlockPrompt(context, decline).negativeButtonText)
        listOf(Build.VERSION_CODES.Q, Build.VERSION_CODES.R).forEach { api ->
            onApi(api)
            assertNull(unlockPrompt(context, decline).negativeButtonText)
        }
    }

    private fun onApi(level: Int) = ReflectionHelpers.setStaticField(Build.VERSION::class.java, "SDK_INT", level)
}
