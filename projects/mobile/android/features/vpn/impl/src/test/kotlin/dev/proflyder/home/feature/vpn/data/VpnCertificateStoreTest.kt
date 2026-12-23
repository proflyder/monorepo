package dev.proflyder.home.feature.vpn.data

import android.net.Uri
import android.security.KeyChain
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import dev.proflyder.home.core.settings.TokenCipher
import dev.proflyder.home.feature.vpn.FakeSettings
import java.io.ByteArrayOutputStream
import java.io.File
import java.security.KeyStore
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class VpnCertificateStoreTest {
    private val application = RuntimeEnvironment.getApplication()
    private val settings = FakeSettings()
    private val uri = Uri.parse("content://documents/home.p12")

    @Test
    fun anImportedCertificateIsOfferedToTheSystemUnderItsName() = runTest(UnconfinedTestDispatcher()) {
        val store = store()
        val bytes = certificate()
        provide(bytes)

        assertEquals(CertificateImport.IMPORTED, store.import(uri, PASSWORD))

        val intent = checkNotNull(store.installIntent())
        assertArrayEquals(bytes, intent.getByteArrayExtra(KeyChain.EXTRA_PKCS12))
        assertEquals(ALIAS, intent.getStringExtra(KeyChain.EXTRA_NAME))
    }

    @Test
    fun aWrongPasswordSavesNothing() = runTest(UnconfinedTestDispatcher()) {
        val store = store()
        provide(certificate())

        assertEquals(CertificateImport.WRONG_PASSWORD, store.import(uri, "other"))

        assertNull(store.installIntent())
        assertEquals("", settings.settings.value?.certificateName)
    }

    @Test
    fun aFileThatIsTooLargeIsRefused() = runTest(UnconfinedTestDispatcher()) {
        provide(ByteArray(VpnCertificateStore.MAX_BYTES + 1))

        assertEquals(CertificateImport.TOO_LARGE, store().import(uri, PASSWORD))
    }

    @Test
    fun clearingRemovesTheCertificateAndItsName() = runTest(UnconfinedTestDispatcher()) {
        val store = store()
        provide(certificate())
        store.import(uri, PASSWORD)

        store.clear()

        assertNull(store.installIntent())
        assertEquals("", settings.settings.value?.certificateName)
    }

    private fun TestScope.store(): VpnCertificateStore {
        val data = PreferenceDataStoreFactory.create(scope = backgroundScope) { File(application.filesDir, "certificate.preferences_pb") }
        return VpnCertificateStore(application, data, VpnSecretBox { ReversingCipher }, settings)
    }

    private fun provide(bytes: ByteArray) =
        shadowOf(application.contentResolver).registerInputStream(uri, bytes.inputStream())

    private fun certificate(): ByteArray {
        val store = KeyStore.getInstance(VpnCertificateStore.PKCS12)
        store.load(null, null)
        val password = PASSWORD.toCharArray()
        store.setEntry(ALIAS, KeyStore.SecretKeyEntry(SecretKeySpec(ByteArray(KEY_BYTES), "AES")), KeyStore.PasswordProtection(password))
        return ByteArrayOutputStream().also { store.store(it, password) }.toByteArray()
    }

    private object ReversingCipher : TokenCipher {
        override fun encrypt(plaintext: String): String = plaintext.reversed()

        override fun decrypt(encoded: String): String = encoded.reversed()
    }

    private companion object {
        const val PASSWORD = "phone"
        const val ALIAS = "home-phone"
        const val KEY_BYTES = 16
    }
}
