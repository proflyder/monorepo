package dev.proflyder.home.core.devicekey

import android.hardware.biometrics.BiometricPrompt
import android.os.CancellationSignal
import java.security.Signature
import java.util.concurrent.Executor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class BiometricSigningTest {
    private class FakeLauncher : BiometricLauncher {
        var crypto: BiometricPrompt.CryptoObject? = null
        var callback: BiometricPrompt.AuthenticationCallback? = null

        override fun authenticate(
            crypto: BiometricPrompt.CryptoObject,
            cancellation: CancellationSignal,
            executor: Executor,
            callback: BiometricPrompt.AuthenticationCallback,
        ) {
            this.crypto = crypto
            this.callback = callback
        }
    }

    private val launcher = FakeLauncher()
    private val signature = Signature.getInstance("SHA256withECDSA")
    private val signing = BiometricSigning()
    private var result: DeviceSignatureResult? = null

    @Test
    fun theSignatureTravelsInsideTheCryptoObject() {
        start()

        assertSame(signature, launcher.crypto?.signature)
        assertNull(result)
    }

    @Test
    fun aDismissedPromptIsCancelledAndAnyOtherErrorFails() {
        start()
        launcher.callback?.onAuthenticationError(BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED, "")
        assertEquals(DeviceSignatureResult.Cancelled, result)

        start()
        launcher.callback?.onAuthenticationError(BiometricPrompt.BIOMETRIC_ERROR_LOCKOUT, "")
        assertEquals(DeviceSignatureResult.Failed(DeviceSignatureFailure.AUTHENTICATION), result)
    }

    @Test
    fun aCancelledRequestReportsNothing() {
        start()
        signing.cancel()
        launcher.callback?.onAuthenticationError(BiometricPrompt.BIOMETRIC_ERROR_CANCELED, "")

        assertNull(result)
    }

    private fun start() {
        val request = SigningRequest(launcher, signature, "payload".toByteArray(), CancellationSignal()) { it.run() }
        signing.start(request) { result = it }
    }
}
