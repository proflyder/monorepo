package dev.proflyder.home.feature.nodes.connector

import android.content.Context
import android.net.ConnectivityManager
import android.os.Build
import android.system.OsConstants
import dev.proflyder.home.core.hub.connector.ConnectionOwner
import dev.proflyder.home.core.hub.connector.OwnerCheck
import dev.zacsweers.metro.Inject
import java.net.InetSocketAddress

internal const val UNKNOWN_UID = -1

internal fun interface ConnectionOwners {
    fun uidOf(client: InetSocketAddress, listener: InetSocketAddress): Int
}

@Inject
internal class SystemConnectionOwners(private val context: Context) : ConnectionOwners {
    override fun uidOf(client: InetSocketAddress, listener: InetSocketAddress): Int {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return UNKNOWN_UID
        val connectivity = context.getSystemService(ConnectivityManager::class.java) ?: return UNKNOWN_UID
        return runCatching { connectivity.getConnectionOwnerUid(OsConstants.IPPROTO_TCP, client, listener) }
            .getOrDefault(UNKNOWN_UID)
    }
}

internal class StockAppOwnerCheck(
    private val appId: String,
    private val owners: ConnectionOwners,
    private val apps: StockApps,
) : OwnerCheck {
    override fun ownerOf(client: InetSocketAddress, listener: InetSocketAddress): ConnectionOwner {
        val uid = owners.uidOf(client, listener)
        return when {
            uid == UNKNOWN_UID -> ConnectionOwner.UNKNOWN
            apps.isOwner(appId, uid) -> ConnectionOwner.EXPECTED_APP
            else -> ConnectionOwner.OTHER_APP
        }
    }
}
