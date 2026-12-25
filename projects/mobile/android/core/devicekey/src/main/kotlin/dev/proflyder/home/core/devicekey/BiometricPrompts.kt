package dev.proflyder.home.core.devicekey

import android.content.Context
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import androidx.annotation.RequiresApi
import java.util.concurrent.Executor

data class PromptText(
    val title: CharSequence,
    val subtitle: CharSequence,
    val cancel: CharSequence,
    val description: CharSequence? = null,
)

class PromptDecline(val executor: Executor, val onDecline: () -> Unit)

@RequiresApi(Build.VERSION_CODES.P)
fun signingPrompt(
    context: Context,
    text: PromptText,
    authentication: KeyAuthentication,
    decline: PromptDecline,
): BiometricPrompt {
    val builder = BiometricPrompt.Builder(context).setTitle(text.title).setSubtitle(text.subtitle)
    text.description?.let(builder::setDescription)
    when {
        Build.VERSION.SDK_INT < Build.VERSION_CODES.R -> builder.setDecline(text.cancel, decline)
        authentication == KeyAuthentication.BIOMETRIC_OR_CREDENTIAL -> builder.allowDeviceCredential()
        else -> builder.requireStrongBiometric().setDecline(text.cancel, decline)
    }
    return builder.build()
}

@RequiresApi(Build.VERSION_CODES.R)
fun BiometricPrompt.Builder.allowDeviceCredential(): BiometricPrompt.Builder = setAllowedAuthenticators(
    BiometricManager.Authenticators.BIOMETRIC_STRONG or BiometricManager.Authenticators.DEVICE_CREDENTIAL,
)

@RequiresApi(Build.VERSION_CODES.R)
private fun BiometricPrompt.Builder.requireStrongBiometric(): BiometricPrompt.Builder =
    setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)

@RequiresApi(Build.VERSION_CODES.P)
fun BiometricPrompt.Builder.setDecline(text: CharSequence, decline: PromptDecline): BiometricPrompt.Builder =
    setNegativeButton(text, decline.executor) { _, _ -> decline.onDecline() }
