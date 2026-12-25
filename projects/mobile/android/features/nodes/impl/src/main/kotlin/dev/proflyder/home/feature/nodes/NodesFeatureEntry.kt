package dev.proflyder.home.feature.nodes

import agenthub.protocol.KeyIds
import androidx.fragment.app.Fragment
import dev.proflyder.home.core.navigation.Destination
import dev.proflyder.home.core.navigation.FeatureEntry
import dev.proflyder.home.core.navigation.RouteCodec
import dev.proflyder.home.core.navigation.RoutePath
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.presentation.EnrolFragment
import dev.proflyder.home.feature.nodes.presentation.MachinesFragment
import dev.proflyder.home.feature.nodes.presentation.NodeFragment
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject

internal object MachinesDestination : Destination {
    override val featureId: String = NodesRoutes.FEATURE_ID
    override val route: String = NodesRoutes.MACHINES
}

internal object EnrolDestination : Destination {
    override val featureId: String = NodesRoutes.FEATURE_ID
    override val route: String = NodesRoutes.ENROL
}

internal data class NodeDestination(val nodeId: String) : Destination {
    override val featureId: String = NodesRoutes.FEATURE_ID
    override val route: String = NodesRoutes.node(nodeId)

    companion object : RouteCodec<NodeDestination> {
        override fun decode(path: RoutePath): NodeDestination? =
            path.tail(NodesRoutes.FEATURE_ID, "node")?.takeIf(KeyIds::isId)?.let(::NodeDestination)
    }
}

@ContributesIntoSet(AppScope::class)
@Inject
class NodesFeatureEntry : FeatureEntry {
    override val id: String = NodesRoutes.FEATURE_ID
    override val order: Int = 23
    override val isTab: Boolean = false
    override val titleRes: Int = R.string.nodes_title
    override val iconRes: Int = R.drawable.nodes_ic_machine
    override val rootDestination: Destination = MachinesDestination
    override val routes: List<RouteCodec<*>> = listOf(
        RouteCodec.fixed(MachinesDestination),
        RouteCodec.fixed(EnrolDestination),
        NodeDestination,
    )

    override fun titleRes(destination: Destination): Int = when (destination) {
        is EnrolDestination -> R.string.nodes_enrol_title
        is NodeDestination -> R.string.nodes_node_title
        else -> titleRes
    }

    override fun createFragment(destination: Destination): Fragment = when (destination) {
        is EnrolDestination -> EnrolFragment()
        is NodeDestination -> NodeFragment()
        else -> MachinesFragment()
    }
}
