package dev.proflyder.home.feature.secrets.presentation

import android.content.Context
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import androidx.annotation.RequiresApi
import dev.proflyder.home.core.devicekey.PromptDecline
import dev.proflyder.home.core.devicekey.PromptText
import dev.proflyder.home.core.devicekey.allowDeviceCredential
import dev.proflyder.home.core.devicekey.setDecline
import dev.proflyder.home.feature.secrets.impl.R

internal fun stepUpText(context: Context) = PromptText(
    title = context.getString(R.string.secrets_stepup_title),
    subtitle = context.getString(R.string.secrets_stepup_message),
    cancel = context.getString(R.string.secrets_cancel),
)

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
