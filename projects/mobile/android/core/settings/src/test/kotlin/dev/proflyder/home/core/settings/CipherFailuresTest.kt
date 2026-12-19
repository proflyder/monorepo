package dev.proflyder.home.core.settings

import java.security.KeyStoreException
import java.security.ProviderException
import javax.crypto.AEADBadTagException
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CipherFailuresTest {
    @Test
    fun aWrongKeyOrBrokenEnvelopeIsPermanent() {
        assertTrue(CipherFailures.isPermanent(AEADBadTagException()))
        assertTrue(CipherFailures.isPermanent(IllegalArgumentException()))
    }

    @Test
    fun aKeystoreHiccupIsNotPermanent() {
        assertFalse(CipherFailures.isPermanent(KeyStoreException()))
        assertFalse(CipherFailures.isPermanent(ProviderException()))
    }
}
