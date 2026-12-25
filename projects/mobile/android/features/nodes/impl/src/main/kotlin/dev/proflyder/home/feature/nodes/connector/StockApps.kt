package dev.proflyder.home.feature.nodes.connector

import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.os.Build
import androidx.annotation.RequiresApi
import dev.proflyder.home.feature.nodes.model.Hex
import dev.zacsweers.metro.Inject
import java.security.MessageDigest

internal data class StockApp(val packageName: String, val certificateSha256: String)

internal enum class StockAppState {
    UNKNOWN,
    MISSING,
    UNTRUSTED,
    READY,
}

internal interface StockApps {
    fun state(appId: String): StockAppState

    fun isOwner(appId: String, uid: Int): Boolean

    fun launchIntent(appId: String): Intent?
}

@Inject
internal class InstalledStockApps(context: Context) : StockApps {
    private val packages: PackageManager = context.packageManager

    override fun state(appId: String): StockAppState {
        val app = KNOWN[appId] ?: return StockAppState.UNKNOWN
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) return StockAppState.UNKNOWN
        val installed = installed(app) ?: return StockAppState.MISSING
        return if (isSignedBy(installed, app)) StockAppState.READY else StockAppState.UNTRUSTED
    }

    override fun isOwner(appId: String, uid: Int): Boolean {
        val app = KNOWN[appId] ?: return false
        val isOnlyPackage = packages.getPackagesForUid(uid)?.toList() == listOf(app.packageName)
        return isOnlyPackage && state(appId) == StockAppState.READY
    }

    override fun launchIntent(appId: String): Intent? =
        KNOWN[appId]?.let { packages.getLaunchIntentForPackage(it.packageName) }

    @RequiresApi(Build.VERSION_CODES.P)
    private fun installed(app: StockApp): PackageInfo? = runCatching {
        packages.getPackageInfo(app.packageName, PackageManager.GET_SIGNING_CERTIFICATES)
    }.getOrNull()

    @RequiresApi(Build.VERSION_CODES.P)
    private fun isSignedBy(info: PackageInfo, app: StockApp): Boolean {
        val signer = info.signingInfo?.apkContentsSigners?.singleOrNull() ?: return false
        return sha256(signer.toByteArray()) == app.certificateSha256
    }

    private fun sha256(bytes: ByteArray): String = Hex.encode(MessageDigest.getInstance("SHA-256").digest(bytes))

    private companion object {
        val KNOWN = mapOf(
            T3_APP_ID to StockApp(
                packageName = "com.t3tools.t3code",
                certificateSha256 = "b9f51ed5a76cd186c95108f21991b7d53a58fda98312a9e353e21a59b24203b6",
            ),
        )
    }
}

internal const val T3_APP_ID = "t3-owner"
internal const val ASSISTANT_APP_ID = "t3-assistant"
