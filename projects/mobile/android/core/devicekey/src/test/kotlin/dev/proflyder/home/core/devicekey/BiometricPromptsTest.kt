package dev.proflyder.home.core.devicekey

import android.hardware.biometrics.BiometricManager.Authenticators
import android.os.Build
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
class BiometricPromptsTest {
    private val context = RuntimeEnvironment.getApplication()
    private val decline = PromptDecline({ it.run() }) {}
    private val text = PromptText(title = "title", subtitle = "subtitle", cancel = "cancel", description = "details")
    private val platform = Build.VERSION.SDK_INT

    @After
    fun tearDown() = onApi(platform)

    @Test
    fun aPromptWithTheScreenLockHasACancelButtonOnlyWhereTheLockIsNotOffered() {
        listOf(Build.VERSION_CODES.P, Build.VERSION_CODES.Q).forEach { api ->
            onApi(api)
            assertEquals("cancel", prompt(KeyAuthentication.BIOMETRIC_OR_CREDENTIAL).negativeButtonText)
        }
        onApi(Build.VERSION_CODES.R)
        assertNull(prompt(KeyAuthentication.BIOMETRIC_OR_CREDENTIAL).negativeButtonText)
    }

    @Test
    fun aBiometricPromptNeverOffersTheScreenLock() {
        val prompt = prompt(KeyAuthentication.BIOMETRIC)

        assertEquals(Authenticators.BIOMETRIC_STRONG, prompt.allowedAuthenticators)
        assertEquals("cancel", prompt.negativeButtonText)
        assertEquals("details", prompt.description)
    }

    private fun prompt(authentication: KeyAuthentication) = signingPrompt(context, text, authentication, decline)

    private fun onApi(level: Int) = ReflectionHelpers.setStaticField(Build.VERSION::class.java, "SDK_INT", level)
}
