package dev.proflyder.home.feature.nodes

import kotlinx.coroutines.flow.StateFlow

object NodesRoutes {
    const val FEATURE_ID: String = "nodes"

    const val MACHINES: String = "nodes/machines"

    const val ENROL: String = "nodes/enrol"

    const val NODE_PREFIX: String = "nodes/node"

    fun node(nodeId: String): String = "$NODE_PREFIX/$nodeId"
}

interface NodesPresence {
    val enrolled: StateFlow<Boolean>
}
