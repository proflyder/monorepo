package dev.proflyder.home.feature.vpn.data

import dev.proflyder.home.core.settings.SealedEntry
import dev.proflyder.home.core.settings.SealedPreferences
import dev.proflyder.home.core.settings.TokenCipher
import dev.zacsweers.metro.Inject

@Inject
internal class VpnSealedPreferences(box: VpnSecretBox) : SealedPreferences {
    override val cipher: TokenCipher = box.cipher
    override val entries: List<SealedEntry> = listOf(
        SealedEntry(VpnKeyVault.KEY_PRIVATE, setOf(RemoteVpnProfiles.KEY_PROFILE, VpnKeyVault.KEY_PUBLIC)),
        SealedEntry(VpnCertificateStore.KEY_P12, setOf(DataStoreVpnSettingsStore.KEY_CERTIFICATE)),
    )
}
