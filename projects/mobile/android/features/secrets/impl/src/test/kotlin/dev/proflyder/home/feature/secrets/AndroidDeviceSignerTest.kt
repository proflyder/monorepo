package dev.proflyder.home.feature.secrets

import android.hardware.biometrics.BiometricPrompt
import android.os.CancellationSignal
import dev.proflyder.home.core.devicekey.BiometricLauncher
import dev.proflyder.home.core.devicekey.DeviceSignatureResult
import dev.proflyder.home.feature.secrets.presentation.AndroidDeviceSigner
import java.util.concurrent.Executor
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AndroidDeviceSignerTest {
    private class FakeLauncher : BiometricLauncher {
        override fun authenticate(
            crypto: BiometricPrompt.CryptoObject,
            cancellation: CancellationSignal,
            executor: Executor,
            callback: BiometricPrompt.AuthenticationCallback,
        ) = Unit
    }

    @Test
    fun anUnsupportedPlatformDoesNotRequestASignature() {
        val signer = AndroidDeviceSigner(RuntimeEnvironment.getApplication()) { FakeLauncher() }
        var result: DeviceSignatureResult? = null

        val activity = Robolectric.buildActivity(SecretsTestActivity::class.java).setup().get()
        signer.requestSignature(
            activity = activity,
            payload = "payload",
            onResult = { result = it },
        )

        assertTrue(result is DeviceSignatureResult.Failed)
    }
}
