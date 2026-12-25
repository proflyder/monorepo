package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.Role
import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.core.designsystem.joinMeta
import dev.proflyder.home.feature.nodes.access.NodeSnapshot
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.model.NodeClient
import dev.proflyder.home.feature.nodes.model.NodeGrant
import kotlin.time.Duration.Companion.seconds

internal class ClientRows(private val texts: NodeTexts) {
    fun of(state: NodeUiState): List<Row> {
        val node = state.node ?: return emptyList()
        val rows = state.clients.items.flatMap { client(it, node, state) }
        return problem(state) + loading(state) + rows + hint(state)
    }

    private fun problem(state: NodeUiState): List<Row> =
        listOfNotNull(state.clients.problem?.let { NodeRow.Note("problem", texts.problem(it), Tone.ERROR) })

    private fun loading(state: NodeUiState): List<Row> {
        val isFirst = state.clients.isLoading && !state.clients.isLoaded
        return if (isFirst) listOf(NodeRow.Note("loading", texts.text(R.string.nodes_loading))) else emptyList()
    }

    private fun hint(state: NodeUiState): List<Row> {
        if (state.clients.items.isEmpty()) return emptyList()
        return listOf(NodeRow.Note("hint", texts.text(R.string.nodes_clients_hint)))
    }

    private fun client(client: NodeClient, node: NodeSnapshot, state: NodeUiState): List<Row> {
        val grants = node.grantsOf(client.id, state.nowNanos)
        val entry = entry(client, node, grants, state)
        return if (state.openedClient == client.id) listOf(entry) + actions(client, node, grants, state) else listOf(entry)
    }

    private fun entry(client: NodeClient, node: NodeSnapshot, grants: List<NodeGrant>, state: NodeUiState): Row {
        val seen = client.seenAtMillis.takeIf { it > 0 }?.let { texts.text(R.string.nodes_seen, texts.moment(it, state.nowMillis)) }
        val longest = grants.maxByOrNull { it.deadlineNanos }
        val isSelf = client.id == node.record.clientId
        return NodeRow.Entry(
            key = "client:${client.id}",
            title = if (isSelf) texts.text(R.string.nodes_this_phone, client.name) else client.name,
            subtitle = texts.context.joinMeta(listOfNotNull(texts.role(client.role), seen)),
            value = longest?.let { texts.duration(it.left(state.nowNanos)) },
            valueTone = Tone.SUCCESS,
            intent = NodeIntent.ToggleClient(client.id),
        )
    }

    private fun actions(client: NodeClient, node: NodeSnapshot, grants: List<NodeGrant>, state: NodeUiState): List<Row> {
        val isSelf = client.id == node.record.clientId
        val open = if (client.role == Role.ROLE_ASSISTANT) assistantRows(client, state) else emptyList()
        val close = if (isSelf) emptyList() else grants.map { closeButton(client, it, state) }
        return open + close + revokeButton(client, state)
    }

    private fun assistantRows(client: NodeClient, state: NodeUiState): List<Row> {
        val apps = state.node?.apps.orEmpty()
        val appOptions = apps.map { ChoiceOption(texts.app(it.id), NodeIntent.ChooseApp(it.id)) }
        val timeOptions = GrantTimes.ASSISTANT.map { ChoiceOption(texts.duration(it.seconds), NodeIntent.ChooseAssistantTime(it)) }
        return listOfNotNull(
            NodeRow.Note("assistant-note", texts.text(R.string.nodes_assistant_note)),
            NodeRow.Choice("assistant-app", appOptions, apps.indexOf(state.app)).takeIf { apps.size > 1 },
            NodeRow.Choice("assistant-time", timeOptions, GrantTimes.ASSISTANT.indexOf(state.assistantSeconds)),
            NodeRow.Button(
                key = "assistant-open",
                text = texts.text(R.string.nodes_open_access),
                kind = ButtonKind.SIDE,
                intent = NodeIntent.OpenForClient(client.id),
                isBusy = state.work == NodeWork.FOR_CLIENT,
                isEnabled = state.app != null,
            ),
        )
    }

    private fun closeButton(client: NodeClient, grant: NodeGrant, state: NodeUiState): Row = NodeRow.Button(
        key = "close:${client.id}:${grant.appId}",
        text = texts.text(R.string.nodes_close_for, texts.app(grant.appId)),
        kind = ButtonKind.REMOVE,
        intent = NodeIntent.CloseForClient(client.id, grant.appId),
        isBusy = state.work == NodeWork.CLOSING_CLIENT,
    )

    private fun revokeButton(client: NodeClient, state: NodeUiState): Row = NodeRow.Button(
        key = "revoke:${client.id}",
        text = texts.text(R.string.nodes_revoke),
        kind = ButtonKind.REMOVE,
        intent = NodeIntent.AskRevoke(client),
        isBusy = state.work == NodeWork.REVOKING,
    )
}
