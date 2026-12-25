package dev.proflyder.home.feature.nodes.connector

import android.content.Context
import android.net.ConnectivityManager
import android.os.Build
import android.os.Process
import android.system.OsConstants
import dev.proflyder.home.core.hub.connector.OwnerCheck
import dev.zacsweers.metro.Inject
import java.net.InetSocketAddress

internal fun interface ConnectionOwners {
    fun uidOf(client: InetSocketAddress, listener: InetSocketAddress): Int?
}

@Inject
internal class SystemConnectionOwners(private val context: Context) : ConnectionOwners {
    override fun uidOf(client: InetSocketAddress, listener: InetSocketAddress): Int? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return null
        val connectivity = context.getSystemService(ConnectivityManager::class.java) ?: return null
        return runCatching { connectivity.getConnectionOwnerUid(OsConstants.IPPROTO_TCP, client, listener) }
            .getOrNull()
            ?.takeIf { it >= Process.FIRST_APPLICATION_UID }
    }
}

internal class StockAppOwnerCheck(
    private val appId: String,
    private val owners: ConnectionOwners,
    private val apps: StockApps,
) : OwnerCheck {
    override fun isExpectedApp(client: InetSocketAddress, listener: InetSocketAddress): Boolean {
        val uid = owners.uidOf(client, listener) ?: return false
        return apps.isOwner(appId, uid)
    }
}
