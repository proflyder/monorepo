package dev.proflyder.home.feature.secrets.presentation

import android.content.Context
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import androidx.annotation.RequiresApi
import dev.proflyder.home.feature.secrets.impl.R
import java.util.concurrent.Executor

internal class PromptDecline(val executor: Executor, val onDecline: () -> Unit)

@RequiresApi(Build.VERSION_CODES.P)
internal fun stepUpPrompt(context: Context, decline: PromptDecline): BiometricPrompt {
    val builder = BiometricPrompt.Builder(context)
        .setTitle(context.getString(R.string.secrets_stepup_title))
        .setSubtitle(context.getString(R.string.secrets_stepup_message))
    when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.R -> builder.allowDeviceCredential()
        else -> builder.setDecline(context.getString(R.string.secrets_cancel), decline)
    }
    return builder.build()
}

@Suppress("DEPRECATION")
@RequiresApi(Build.VERSION_CODES.P)
internal fun unlockPrompt(context: Context, decline: PromptDecline): BiometricPrompt {
    val builder = BiometricPrompt.Builder(context)
        .setTitle(context.getString(R.string.secrets_biometric_title))
        .setSubtitle(context.getString(R.string.secrets_biometric_subtitle))
    when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.R -> builder.allowDeviceCredential()
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q -> builder.setDeviceCredentialAllowed(true)
        else -> builder.setDecline(context.getString(R.string.secrets_use_screen_lock), decline)
    }
    return builder.build()
}

@RequiresApi(Build.VERSION_CODES.R)
private fun BiometricPrompt.Builder.allowDeviceCredential() = setAllowedAuthenticators(
    BiometricManager.Authenticators.BIOMETRIC_STRONG or BiometricManager.Authenticators.DEVICE_CREDENTIAL,
)

@RequiresApi(Build.VERSION_CODES.P)
private fun BiometricPrompt.Builder.setDecline(text: String, decline: PromptDecline) =
    setNegativeButton(text, decline.executor) { _, _ -> decline.onDecline() }
