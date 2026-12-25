package dev.proflyder.home.core.devicekey

import android.content.Context
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.UserNotAuthenticatedException
import androidx.annotation.RequiresApi
import java.security.Signature
import java.util.concurrent.Executor

interface BiometricLauncher {
    fun authenticate(
        crypto: BiometricPrompt.CryptoObject,
        cancellation: CancellationSignal,
        executor: Executor,
        callback: BiometricPrompt.AuthenticationCallback,
    )
}

@RequiresApi(Build.VERSION_CODES.P)
class PlatformBiometricLauncher(
    private val context: Context,
    private val text: PromptText,
    private val authentication: KeyAuthentication,
) : BiometricLauncher {
    override fun authenticate(
        crypto: BiometricPrompt.CryptoObject,
        cancellation: CancellationSignal,
        executor: Executor,
        callback: BiometricPrompt.AuthenticationCallback,
    ) {
        val decline = PromptDecline(executor) {
            callback.onAuthenticationError(BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED, "")
        }
        signingPrompt(context, text, authentication, decline).authenticate(crypto, cancellation, executor, callback)
    }
}

class SigningRequest(
    val launcher: BiometricLauncher,
    val signature: Signature,
    val payload: ByteArray,
    val cancellation: CancellationSignal,
    val executor: Executor,
)

@RequiresApi(Build.VERSION_CODES.P)
class BiometricSigning {
    private var pending: ((DeviceSignatureResult) -> Unit)? = null
    private var signal: CancellationSignal? = null

    fun start(request: SigningRequest, onResult: (DeviceSignatureResult) -> Unit) {
        pending = onResult
        signal = request.cancellation
        request.launcher.authenticate(
            BiometricPrompt.CryptoObject(request.signature),
            request.cancellation,
            request.executor,
            Callback(request.payload),
        )
    }

    fun cancel() {
        signal?.cancel()
        signal = null
        pending = null
    }

    private fun finish(result: DeviceSignatureResult) {
        val callback = pending
        pending = null
        signal = null
        callback?.invoke(result)
    }

    private inner class Callback(private val payload: ByteArray) : BiometricPrompt.AuthenticationCallback() {
        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
            val crypto = result.cryptoObject?.signature
            finish(crypto?.let(::sign) ?: DeviceSignatureResult.Failed(DeviceSignatureFailure.KEYSTORE))
        }

        override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
            finish(errorResult(errorCode))
        }

        private fun sign(signature: Signature): DeviceSignatureResult = runCatching {
            signature.update(payload)
            signature.sign()
        }.fold(
            onSuccess = { DeviceSignatureResult.Signed(it) },
            onFailure = { DeviceSignatureResult.Failed(signFailureOf(it)) },
        )
    }

    private fun errorResult(errorCode: Int): DeviceSignatureResult = when (errorCode) {
        BiometricPrompt.BIOMETRIC_ERROR_CANCELED,
        BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED,
        -> DeviceSignatureResult.Cancelled
        else -> DeviceSignatureResult.Failed(DeviceSignatureFailure.AUTHENTICATION)
    }

    private fun signFailureOf(error: Throwable): DeviceSignatureFailure = when (error) {
        is KeyPermanentlyInvalidatedException -> DeviceSignatureFailure.KEY_INVALIDATED
        is UserNotAuthenticatedException -> DeviceSignatureFailure.AUTHENTICATION
        else -> DeviceSignatureFailure.KEYSTORE
    }
}
