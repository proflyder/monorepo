package dev.proflyder.home.feature.nodes.presentation

import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.feature.nodes.access.NodeSnapshot
import dev.proflyder.home.feature.nodes.impl.R

internal class MachineRows(private val texts: NodeTexts) {
    private val stage = NodeStage(texts)

    fun of(state: MachinesUiState): List<NodeRow<MachinesIntent>> {
        val nodes = state.nodes.orEmpty()
        if (nodes.isEmpty()) return emptyList()
        return nodes.map { machine(it, state) } + listOfNotNull(notStopped(state), add(), stop(state))
    }

    private fun machine(node: NodeSnapshot, state: MachinesUiState): NodeRow<MachinesIntent> {
        val now = stage.of(node, state.nowNanos, state.nowMillis)
        return NodeRow.Entry(
            key = "node:${node.id}",
            title = node.name,
            subtitle = now.text,
            subtitleTone = now.tone,
            intent = MachinesIntent.Open(node.id),
            hasChevron = true,
        )
    }

    private fun notStopped(state: MachinesUiState): NodeRow<MachinesIntent>? {
        val names = state.notStopped.takeIf { it.isNotEmpty() } ?: return null
        return NodeRow.Note("not-stopped", texts.text(R.string.nodes_not_stopped, names.joinToString()), Tone.ERROR)
    }

    private fun add(): NodeRow<MachinesIntent> =
        NodeRow.Button("add", texts.text(R.string.nodes_add), ButtonKind.SIDE, MachinesIntent.Add)

    private fun stop(state: MachinesUiState): NodeRow<MachinesIntent> = NodeRow.Button(
        key = "stop",
        text = texts.text(R.string.nodes_stop_all),
        kind = ButtonKind.REMOVE,
        intent = MachinesIntent.AskStopAll,
        isBusy = state.isStopping,
    )
}
