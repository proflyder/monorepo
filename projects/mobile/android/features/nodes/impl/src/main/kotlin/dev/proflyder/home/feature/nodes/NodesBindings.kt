package dev.proflyder.home.feature.nodes

import dev.proflyder.home.core.hub.HubConnections
import dev.proflyder.home.core.hub.HubDialer
import dev.proflyder.home.core.navigation.DeepLinkSource
import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.proflyder.home.feature.nodes.access.NodeBoard
import dev.proflyder.home.feature.nodes.connector.ConnectionOwners
import dev.proflyder.home.feature.nodes.connector.InstalledStockApps
import dev.proflyder.home.feature.nodes.connector.RelayRoutes
import dev.proflyder.home.feature.nodes.connector.StockApps
import dev.proflyder.home.feature.nodes.connector.SystemConnectionOwners
import dev.proflyder.home.feature.nodes.connector.VpnRelayRoutes
import dev.proflyder.home.feature.nodes.data.DataStoreNodeStore
import dev.proflyder.home.feature.nodes.data.NodeStore
import dev.proflyder.home.feature.nodes.enrol.InviteLinkSource
import dev.proflyder.home.feature.nodes.hub.AndroidSocketLiveness
import dev.proflyder.home.feature.nodes.hub.AndroidTlsPlatform
import dev.proflyder.home.feature.nodes.hub.HubNodeGateway
import dev.proflyder.home.feature.nodes.hub.NodeGateway
import dev.proflyder.home.feature.nodes.identity.AndroidNodeKeys
import dev.proflyder.home.feature.nodes.identity.NodeKeys
import dev.proflyder.home.feature.nodes.service.EnrolmentServiceStarter
import dev.proflyder.home.feature.nodes.service.NodeAccessServiceStarter
import dev.proflyder.home.feature.nodes.signal.AgentSignalNotifier
import dev.proflyder.home.feature.nodes.tap.AccessPrompts
import dev.proflyder.home.feature.push.AgentSignalReceiver
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.BindingContainer
import dev.zacsweers.metro.Binds
import dev.zacsweers.metro.ContributesTo
import dev.zacsweers.metro.IntoSet
import dev.zacsweers.metro.Provides
import kotlinx.coroutines.CoroutineDispatcher

@ContributesTo(AppScope::class)
@BindingContainer
abstract class NodesBindings {
    @Binds
    internal abstract fun presence(impl: NodeBoard): NodesPresence

    @Binds
    internal abstract fun keys(impl: AndroidNodeKeys): NodeKeys

    @Binds
    internal abstract fun store(impl: DataStoreNodeStore): NodeStore

    @Binds
    internal abstract fun gateway(impl: HubNodeGateway): NodeGateway

    @Binds
    internal abstract fun owners(impl: SystemConnectionOwners): ConnectionOwners

    @Binds
    internal abstract fun routes(impl: VpnRelayRoutes): RelayRoutes

    @Binds
    internal abstract fun apps(impl: InstalledStockApps): StockApps

    @Binds
    @IntoSet
    internal abstract fun boardStart(impl: NodeBoard): AppStartable

    @Binds
    @IntoSet
    internal abstract fun serviceStart(impl: NodeAccessServiceStarter): AppStartable

    @Binds
    @IntoSet
    internal abstract fun enrolmentStart(impl: EnrolmentServiceStarter): AppStartable

    @Binds
    @IntoSet
    internal abstract fun promptStart(impl: AccessPrompts): AppStartable

    @Binds
    @IntoSet
    internal abstract fun inviteLinks(impl: InviteLinkSource): DeepLinkSource

    @Binds
    @IntoSet
    internal abstract fun signals(impl: AgentSignalNotifier): AgentSignalReceiver

    companion object {
        @Provides
        fun connections(@IoDispatcher io: CoroutineDispatcher): HubConnections =
            HubDialer(AndroidTlsPlatform(), io, liveness = AndroidSocketLiveness())
    }
}
