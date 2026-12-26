package dev.proflyder.home.core.devicekey

import android.os.Build
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import androidx.annotation.RequiresApi
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.cert.X509Certificate

class KeystoreKeys {
    fun aliases(prefix: String): List<String> =
        runCatching { keyStore().aliases().toList() }.getOrDefault(emptyList()).filter { it.startsWith(prefix) }

    fun publicKey(alias: String): ByteArray? =
        runCatching { keyStore().getCertificate(alias)?.publicKey?.encoded }.getOrNull()

    fun privateKey(alias: String): PrivateKey? =
        runCatching { keyStore().getKey(alias, null) as? PrivateKey }.getOrNull()

    fun certificates(alias: String): List<X509Certificate> =
        runCatching { keyStore().getCertificateChain(alias)?.filterIsInstance<X509Certificate>() }.getOrNull().orEmpty()

    fun delete(alias: String) {
        runCatching { keyStore().deleteEntry(alias) }
    }

    fun signingKey(alias: String): SigningKey {
        val key = privateKey(alias) ?: return SigningKey.Failed(DeviceSignatureFailure.KEY_MISSING)
        return runCatching { Signature.getInstance(SIGNATURE).apply { initSign(key) } }.fold(
            onSuccess = { SigningKey.Ready(it) },
            onFailure = { SigningKey.Failed(failureOf(it)) },
        )
    }

    @RequiresApi(Build.VERSION_CODES.P)
    fun create(request: KeyRequest): KeyPair? =
        unlockedDeviceChoices(request).firstNotNullOfOrNull { unlockedDevice -> generate(request, unlockedDevice) }

    @RequiresApi(Build.VERSION_CODES.P)
    private fun generate(request: KeyRequest, unlockedDevice: Boolean): KeyPair? = runCatching {
        val generator = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, PROVIDER)
        generator.initialize(keyParameters(request, unlockedDevice))
        generator.generateKeyPair()
    }.onFailure { delete(request.alias) }.getOrNull()

    private fun failureOf(error: Throwable): DeviceSignatureFailure = when (error) {
        is KeyPermanentlyInvalidatedException -> DeviceSignatureFailure.KEY_INVALIDATED
        else -> DeviceSignatureFailure.KEYSTORE
    }

    private fun keyStore(): KeyStore = KeyStore.getInstance(PROVIDER).apply { load(null) }

    private companion object {
        const val PROVIDER = "AndroidKeyStore"
        const val SIGNATURE = "SHA256withECDSA"
    }
}
