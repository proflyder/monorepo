package dev.proflyder.home.core.devicekey

import android.security.keystore.KeyProperties
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class KeyParametersTest {
    private val challenge = "challenge".toByteArray()

    @Test
    fun anApprovalKeyAsksForAStrongBiometricOnEveryUseAndDiesWithANewFingerprint() {
        val spec = parameters(KeyAuthentication.BIOMETRIC)

        assertTrue(spec.isUserAuthenticationRequired)
        assertEquals(KeyProperties.AUTH_BIOMETRIC_STRONG, spec.userAuthenticationType)
        assertEquals(0, spec.userAuthenticationValidityDurationSeconds)
        assertTrue(spec.isInvalidatedByBiometricEnrollment)
        assertArrayEquals(arrayOf(KeyProperties.DIGEST_SHA256), spec.digests)
        assertArrayEquals(challenge, spec.attestationChallenge)
    }

    @Test
    fun aStepUpKeyAlsoAcceptsTheScreenLock() {
        val spec = parameters(KeyAuthentication.BIOMETRIC_OR_CREDENTIAL)

        assertEquals(KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL, spec.userAuthenticationType)
    }

    @Test
    fun aTlsKeyNeedsNoPromptAndSignsAReadyDigest() {
        val request = KeyRequest("tls", challenge, KeyAuthentication.NONE, signsForTls = true)
        val spec = keyParameters(request, unlockedDeviceChoices(request).single())

        assertFalse(spec.isUserAuthenticationRequired)
        assertFalse(spec.isUnlockedDeviceRequired)
        assertArrayEquals(arrayOf(KeyProperties.DIGEST_NONE, KeyProperties.DIGEST_SHA256), spec.digests)
    }

    @Test
    fun theUnlockedDeviceRequirementIsRelaxedLast() {
        val request = KeyRequest("key", challenge, KeyAuthentication.BIOMETRIC)

        assertEquals(listOf(true, false), unlockedDeviceChoices(request))
    }

    @Test
    fun noKeyAsksForStrongBox() {
        KeyAuthentication.entries.forEach { assertFalse(parameters(it).isStrongBoxBacked) }
    }

    private fun parameters(authentication: KeyAuthentication) =
        KeyRequest("key", challenge, authentication).let { keyParameters(it, unlockedDeviceChoices(it).first()) }
}
