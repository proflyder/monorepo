package dev.proflyder.home.core.devicekey

import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import androidx.annotation.RequiresApi
import java.security.spec.ECGenParameterSpec

internal fun unlockedDeviceChoices(request: KeyRequest): List<Boolean> =
    if (request.authentication == KeyAuthentication.NONE) listOf(false) else listOf(true, false)

@RequiresApi(Build.VERSION_CODES.P)
internal fun keyParameters(request: KeyRequest, unlockedDevice: Boolean): KeyGenParameterSpec {
    val builder = KeyGenParameterSpec.Builder(request.alias, KeyProperties.PURPOSE_SIGN)
        .setAlgorithmParameterSpec(ECGenParameterSpec(CURVE))
        .setDigests(*digestsOf(request))
        .setAttestationChallenge(request.attestationChallenge)
        .setUnlockedDeviceRequired(unlockedDevice)
    if (request.authentication != KeyAuthentication.NONE) builder.requireEveryUse(request.authentication)
    return builder.build()
}

private fun digestsOf(request: KeyRequest): Array<String> = when (request.signsForTls) {
    true -> arrayOf(KeyProperties.DIGEST_NONE, KeyProperties.DIGEST_SHA256)
    false -> arrayOf(KeyProperties.DIGEST_SHA256)
}

private fun KeyGenParameterSpec.Builder.requireEveryUse(authentication: KeyAuthentication) {
    setUserAuthenticationRequired(true)
    setInvalidatedByBiometricEnrollment(true)
    when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.R -> setUserAuthenticationParameters(0, authenticatorsOf(authentication))
        else -> requireEveryUseLegacy()
    }
}

@RequiresApi(Build.VERSION_CODES.R)
private fun authenticatorsOf(authentication: KeyAuthentication): Int = when (authentication) {
    KeyAuthentication.BIOMETRIC_OR_CREDENTIAL -> KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL
    else -> KeyProperties.AUTH_BIOMETRIC_STRONG
}

@Suppress("DEPRECATION")
private fun KeyGenParameterSpec.Builder.requireEveryUseLegacy() {
    setUserAuthenticationValidityDurationSeconds(-1)
}

private const val CURVE = "secp256r1"
