package dev.proflyder.home.feature.nodes.data

import dev.proflyder.home.feature.nodes.model.NodeRecord
import kotlinx.coroutines.flow.StateFlow

internal class StoredNodes(val records: List<NodeRecord>, val nextHost: Int)

internal interface NodeStore {
    val records: StateFlow<List<NodeRecord>?>

    suspend fun stored(): StoredNodes?

    suspend fun put(record: NodeRecord): Boolean

    suspend fun change(nodeId: String, change: (NodeRecord) -> NodeRecord): Boolean

    suspend fun remove(nodeId: String): Boolean
}
