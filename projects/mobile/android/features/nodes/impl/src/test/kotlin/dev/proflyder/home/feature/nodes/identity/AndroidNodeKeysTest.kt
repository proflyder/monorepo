package dev.proflyder.home.feature.nodes.identity

import android.hardware.biometrics.BiometricManager
import android.os.Build
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.util.ReflectionHelpers

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AndroidNodeKeysTest {
    private val keys = AndroidNodeKeys(RuntimeEnvironment.getApplication())

    @Test
    fun aPhoneWithAStrongBiometricCanEnrol() = assertEquals(PhoneSupport.READY, keys.support())

    @Test
    @Config(shadows = [PinOnlyPhone::class])
    fun aPhoneWithoutAStrongBiometricCannotEnrol() {
        assertEquals(PhoneSupport.NO_BIOMETRIC, keys.support())
    }

    @Test
    fun anOldAndroidCannotEnrolAndCreatesNoKey() {
        ReflectionHelpers.setStaticField(Build.VERSION::class.java, "SDK_INT", Build.VERSION_CODES.R)
        assertEquals(PhoneSupport.OLD_ANDROID, keys.support())
        assertNull(keys.createChannelKey(ByteArray(32)))
        assertNull(keys.createApprovalKey(ByteArray(32)))
    }
}

@Implements(BiometricManager::class)
class PinOnlyPhone {
    @Implementation
    fun canAuthenticate(authenticators: Int): Int = when (authenticators) {
        BiometricManager.Authenticators.BIOMETRIC_STRONG -> BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED
        else -> BiometricManager.BIOMETRIC_SUCCESS
    }
}
