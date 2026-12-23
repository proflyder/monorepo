package dev.proflyder.home.feature.system.data

import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.SystemSnapshot
import dev.proflyder.home.core.network.SystemDashboardClient
import dev.proflyder.home.feature.system.SystemRepository
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class HttpSystemRepository(
    client: SystemDashboardClient,
    scope: CoroutineScope,
) : SystemRepository by PollingSystemRepository(SystemSnapshotLoader(client)::load, scope, SystemRefreshPolicy())

internal data class SystemLoad(val snapshot: SystemSnapshot, val failure: RemoteFailure? = null)

internal class SystemSnapshotLoader(private val client: SystemDashboardClient) {
    suspend fun load(): SystemLoad = coroutineScope { loadAll(this) }

    private suspend fun loadAll(scope: CoroutineScope): SystemLoad {
        val summary = scope.async { client.summary() }
        val hosts = scope.async { client.hosts() }
        val cluster = scope.async { client.cluster() }
        val devices = scope.async { client.devices() }
        return SystemLoad(
            snapshot = SystemSnapshot(
                summary = summary.await().getOrNull(),
                hosts = hosts.await().getOrNull(),
                cluster = cluster.await().getOrNull(),
                devices = devices.await().getOrNull(),
            ),
            failure = listOf(summary, hosts, cluster, devices).firstNotNullOfOrNull { it.await().failureOrNull() },
        )
    }
}
