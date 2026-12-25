package dev.proflyder.home.feature.push

import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.BindingContainer
import dev.zacsweers.metro.ContributesTo
import dev.zacsweers.metro.Multibinds

internal object AgentSignals {
    const val TYPE: String = "agent_signal"
    const val KEY_VERSION: String = "v"
    const val KEY_KIND: String = "kind"
    const val KEY_NODE: String = "node_id"
    const val KEY_REF: String = "ref"
    const val KEY_TIME: String = "occurred_at_unix_ms"
    private const val VERSION = "1"
    private val NODE_ID = Regex("[a-z2-7]{32}")
    private val REF = Regex("[0-9a-f]{32}")

    fun decode(data: Map<String, String>): AgentSignal? {
        if (data[KEY_VERSION] != VERSION) return null
        val kind = AgentSignalKind.parse(data[KEY_KIND]) ?: return null
        val node = data[KEY_NODE]?.takeIf(NODE_ID::matches)
        val ref = data[KEY_REF]?.takeIf(REF::matches)
        val time = data[KEY_TIME]?.toLongOrNull()?.takeIf { it > 0 }
        if (node == null || ref == null || time == null) return null
        return AgentSignal(kind, node, ref, time)
    }
}

@ContributesTo(AppScope::class)
@BindingContainer
interface AgentSignalMultibindings {
    @Multibinds(allowEmpty = true)
    fun receivers(): Set<AgentSignalReceiver>
}
