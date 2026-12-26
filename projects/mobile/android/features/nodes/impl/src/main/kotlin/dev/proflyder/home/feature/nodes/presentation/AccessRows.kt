package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.Role
import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.core.designsystem.joinMeta
import dev.proflyder.home.feature.nodes.access.NodeSnapshot
import dev.proflyder.home.feature.nodes.connector.RelayRoute
import dev.proflyder.home.feature.nodes.connector.StockAppState
import dev.proflyder.home.feature.nodes.identity.ApprovalKeyState
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.model.ClockTrouble
import dev.proflyder.home.feature.nodes.model.NodeApp
import dev.proflyder.home.feature.nodes.model.NodeGrant
import kotlin.time.Duration.Companion.seconds

internal class AccessRows(private val texts: NodeTexts) {
    private val stage = NodeStage(texts)
    private val connection = ConnectionRows(texts)

    fun of(state: NodeUiState): List<Row> {
        val node = state.node ?: return emptyList()
        if (node.isRemoved) return listOf(status(node, state), forget())
        return listOf(status(node, state)) + connection.routeRows(state.route) + clockRows(node) + keyRows(node) + appRows(state) + footer(node, state)
    }

    private fun status(node: NodeSnapshot, state: NodeUiState): Row {
        val now = stage.of(node, state.nowNanos, state.nowMillis)
        return NodeRow.Entry("status", texts.text(R.string.nodes_access), subtitle = now.text, subtitleTone = now.tone)
    }

    private fun clockRows(node: NodeSnapshot): List<Row> =
        listOfNotNull(node.live.reading?.clock?.let { NodeRow.Note("clock", texts.clock(it), clockTone(it)) })

    private fun clockTone(trouble: ClockTrouble): Tone =
        if (trouble == ClockTrouble.NodeBootClock) Tone.ERROR else Tone.WARNING

    private fun keyRows(node: NodeSnapshot): List<Row> {
        if (node.live.approvalKey == ApprovalKeyState.READY) return emptyList()
        return listOf(
            NodeRow.Note("key-note", texts.text(R.string.nodes_key_invalidated), Tone.ERROR),
            NodeRow.Button("key-button", texts.text(R.string.nodes_enrol_again), ButtonKind.SIDE, NodeIntent.EnrolAgain),
        )
    }

    private fun appRows(state: NodeUiState): List<Row> {
        val app = state.app ?: return emptyList()
        val grant = state.grant
        val access = if (grant == null) closedRows(state) else openRows(state, app, grant)
        return listOf(appSection()) + appChoice(state) + appEntry(app) + access
    }

    private fun appSection(): Row = NodeRow.Section("app-section", texts.text(R.string.nodes_app))

    private fun appChoice(state: NodeUiState): List<Row> {
        val apps = state.node?.apps.orEmpty()
        if (apps.size < 2) return emptyList()
        val options = apps.map { ChoiceOption(texts.app(it.id), NodeIntent.ChooseApp(it.id)) }
        return listOf(NodeRow.Choice("app-choice", options, apps.indexOf(state.app)))
    }

    private fun appEntry(app: NodeApp): Row = NodeRow.Entry(
        key = "app",
        title = texts.app(app.id),
        value = texts.text(if (app.isRunning) R.string.nodes_app_running else R.string.nodes_app_down),
        valueTone = if (app.isRunning) Tone.SUCCESS else Tone.ERROR,
    )

    private fun closedRows(state: NodeUiState): List<Row> {
        val isLocked = state.node?.live?.reading?.isLocked == true
        if (isLocked) return listOf(NodeRow.Note("locked", texts.text(R.string.nodes_refused_locked), Tone.WARNING))
        if (state.times.isEmpty()) return listOf(NodeRow.Note("no-time", texts.text(R.string.nodes_refused_role)))
        return closedNote(state) + listOf(timeSection(), times(state), openButton(state))
    }

    private fun closedNote(state: NodeUiState): List<Row> {
        val app = state.app?.takeIf { state.route == RelayRoute.OPEN && state.node?.live?.problem == null } ?: return emptyList()
        return listOf(NodeRow.Note("closed", texts.text(R.string.nodes_closed, texts.app(app.id))))
    }

    private fun openRows(state: NodeUiState, app: NodeApp, grant: NodeGrant): List<Row> =
        listOf(deadline(state, grant)) + connection.of(state, app) + listOfNotNull(
            timeSection(),
            times(state).takeIf { state.times.isNotEmpty() },
            renewButton(state),
            closeButton(state),
        )

    private fun deadline(state: NodeUiState, grant: NodeGrant): Row {
        val left = grant.left(state.nowNanos)
        val until = texts.moment(state.nowMillis + left.inWholeMilliseconds, state.nowMillis + left.inWholeMilliseconds)
        return NodeRow.Entry(
            key = "deadline",
            title = texts.text(R.string.nodes_open_until, until),
            value = texts.duration(left),
            valueTone = Tone.SUCCESS,
        )
    }

    private fun timeSection(): Row = NodeRow.Section("time-section", texts.text(R.string.nodes_duration))

    private fun times(state: NodeUiState): Row {
        val options = state.times.map { ChoiceOption(texts.duration(it.seconds), NodeIntent.ChooseTime(it)) }
        return NodeRow.Choice("times", options, state.times.indexOf(state.chosenTime))
    }

    private fun openButton(state: NodeUiState): Row = NodeRow.Button(
        key = "open",
        text = texts.text(R.string.nodes_open_access),
        kind = ButtonKind.MAIN,
        intent = NodeIntent.OpenAccess,
        isBusy = state.work == NodeWork.OPENING,
        isEnabled = state.isFree || state.work == NodeWork.OPENING,
    )

    private fun renewButton(state: NodeUiState): Row = NodeRow.Button(
        key = "renew",
        text = texts.text(R.string.nodes_renew_access),
        kind = ButtonKind.SIDE,
        intent = NodeIntent.RenewAccess,
        isBusy = state.work == NodeWork.OPENING,
        isEnabled = state.isFree || state.work == NodeWork.OPENING,
    )

    private fun closeButton(state: NodeUiState): Row = NodeRow.Button(
        key = "close",
        text = texts.text(R.string.nodes_close_access),
        kind = ButtonKind.REMOVE,
        intent = NodeIntent.CloseAccess,
        isBusy = state.work == NodeWork.CLOSING,
        isEnabled = state.isFree || state.work == NodeWork.CLOSING,
    )

    private fun footer(node: NodeSnapshot, state: NodeUiState): List<Row> = listOfNotNull(
        NodeRow.Section("more", texts.text(R.string.nodes_more)),
        assistant(node, state).takeIf { node.record.isOwner },
        forget(),
        NodeRow.Button(
            key = "stop",
            text = texts.text(R.string.nodes_stop_node),
            kind = ButtonKind.REMOVE,
            intent = NodeIntent.AskStop,
            isBusy = state.work == NodeWork.STOPPING,
        ),
    )

    private fun assistant(node: NodeSnapshot, state: NodeUiState): Row {
        val grant = node.live.reading?.grants.orEmpty()
            .filter { it.role == Role.ROLE_ASSISTANT && it.isOpen(state.nowNanos) }
            .maxByOrNull { it.deadlineNanos }
        return NodeRow.Entry(
            key = "assistant",
            title = texts.text(R.string.nodes_role_assistant),
            subtitle = state.assistantApp?.let(::assistantLimit) ?: texts.text(R.string.nodes_assistant_missing),
            value = grant?.let { texts.duration(it.left(state.nowNanos)) } ?: texts.text(R.string.nodes_off),
            intent = NodeIntent.ShowTab(NodeTab.CLIENTS),
            hasChevron = true,
        )
    }

    private fun assistantLimit(app: NodeApp): String = texts.context.joinMeta(listOf(app.id, texts.limit(app)))

    private fun forget(): Row = NodeRow.Entry(
        key = "forget",
        title = texts.text(R.string.nodes_forget),
        subtitle = texts.text(R.string.nodes_forget_hint),
        intent = NodeIntent.AskForget,
    )
}

internal fun StockAppState.noteText(): Int? = when (this) {
    StockAppState.READY -> null
    StockAppState.UNKNOWN -> R.string.nodes_phone_app_unknown
    StockAppState.MISSING -> R.string.nodes_phone_app_missing
    StockAppState.UNTRUSTED -> R.string.nodes_phone_app_untrusted
}
