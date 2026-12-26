package dev.proflyder.home.feature.nodes.connector

import android.content.pm.PackageInfo
import android.content.pm.Signature
import android.content.pm.SigningInfo
import android.os.Build
import android.os.Process
import dev.proflyder.home.core.hub.connector.ConnectionOwner
import java.net.InetAddress
import java.net.InetSocketAddress
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.util.ReflectionHelpers

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class StockAppsTest {
    private val context = RuntimeEnvironment.getApplication()
    private val apps = InstalledStockApps(context)
    private val packages = shadowOf(context.packageManager)
    private val here = InetSocketAddress(InetAddress.getByName("127.0.0.2"), 42_100)

    @Test
    fun anUnknownAppAndAMissingClientAreTold() {
        assertEquals(StockAppState.UNKNOWN, apps.state("terminal"))
        assertEquals(StockAppState.MISSING, apps.state(T3_APP_ID))
        assertFalse(apps.isOwner("terminal", UID))
        assertFalse(apps.isOwner(T3_APP_ID, UID))
    }

    @Test
    fun aPackageWithTheNameButAnotherSignatureIsUntrusted() {
        install(PACKAGE, Signature(byteArrayOf(1, 2, 3)))

        assertEquals(StockAppState.UNTRUSTED, apps.state(T3_APP_ID))
        assertFalse(apps.isOwner(T3_APP_ID, UID))
    }

    @Test
    fun aPackageWithoutOrWithSeveralSignersIsUntrusted() {
        install(PACKAGE)
        assertEquals(StockAppState.UNTRUSTED, apps.state(T3_APP_ID))

        install(PACKAGE, Signature(byteArrayOf(1)), Signature(byteArrayOf(2)))
        assertEquals(StockAppState.UNTRUSTED, apps.state(T3_APP_ID))
    }

    @Test
    fun theOwnerIsTheAppAnotherAppOrUnknown() {
        val known = ownerCheck(ConnectionOwners { _, _ -> UID })
        val other = ownerCheck(ConnectionOwners { _, _ -> UID + 1 })
        val silent = ownerCheck(ConnectionOwners { _, _ -> UNKNOWN_UID })

        assertEquals(ConnectionOwner.EXPECTED_APP, known.ownerOf(here, here))
        assertEquals(ConnectionOwner.OTHER_APP, other.ownerOf(here, here))
        assertEquals(ConnectionOwner.UNKNOWN, silent.ownerOf(here, here))
    }

    @Test
    fun aSystemAccountIsAnotherApp() {
        assertEquals(Process.ROOT_UID, SystemConnectionOwners(context).uidOf(here, here))
        assertEquals(ConnectionOwner.OTHER_APP, ownerCheck(SystemConnectionOwners(context)).ownerOf(here, here))
    }

    @Test
    fun anOldAndroidCannotNameTheOwner() {
        ReflectionHelpers.setStaticField(Build.VERSION::class.java, "SDK_INT", Build.VERSION_CODES.P)
        assertEquals(UNKNOWN_UID, SystemConnectionOwners(context).uidOf(here, here))
    }

    private fun ownerCheck(owners: ConnectionOwners) = StockAppOwnerCheck(T3_APP_ID, owners, object : StockApps by apps {
        override fun isOwner(appId: String, uid: Int): Boolean = appId == T3_APP_ID && uid == UID
    })

    private fun install(name: String, vararg signers: Signature) {
        val signing = SigningInfo()
        shadowOf(signing).setSignatures(signers)
        packages.installPackage(PackageInfo().apply {
            packageName = name
            signingInfo = signing
        })
        packages.setPackagesForUid(UID, name)
    }

    private companion object {
        const val PACKAGE = "com.t3tools.t3code"
        const val UID = 10_200
    }
}
