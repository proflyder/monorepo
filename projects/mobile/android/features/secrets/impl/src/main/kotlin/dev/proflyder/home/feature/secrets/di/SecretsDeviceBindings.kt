package dev.proflyder.home.feature.secrets.di

import android.content.Context
import dev.proflyder.home.feature.secrets.presentation.SecretsDeviceSigner
import dev.proflyder.home.feature.secrets.presentation.deviceSigner
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.BindingContainer
import dev.zacsweers.metro.ContributesTo
import dev.zacsweers.metro.Provides

@ContributesTo(AppScope::class)
@BindingContainer
object SecretsDeviceBindings {
    @Provides
    internal fun signer(context: Context): SecretsDeviceSigner = deviceSigner(context)
}
