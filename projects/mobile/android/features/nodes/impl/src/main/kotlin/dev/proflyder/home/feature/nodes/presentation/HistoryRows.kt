package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.AuditAction
import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.core.designsystem.joinMeta
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.model.HistoryLine
import kotlin.time.Duration.Companion.seconds

internal class HistoryRows(private val texts: NodeTexts) {
    fun of(state: NodeUiState): List<Row> {
        val history = state.history
        val problem = history.problem?.let { NodeRow.Note("problem", texts.problem(it), Tone.ERROR) }
        val isEmpty = history.isLoaded && history.items.isEmpty() && problem == null
        return listOfNotNull(
            problem,
            NodeRow.Note("loading", texts.text(R.string.nodes_loading)).takeIf { history.isLoading && !history.isLoaded },
            NodeRow.Note("empty", texts.text(R.string.nodes_history_empty)).takeIf { isEmpty },
        ) + lines(state) + more(history)
    }

    private fun lines(state: NodeUiState): List<Row> {
        val names = names(state)
        return state.history.items.map { line(it, names, state.nowMillis) }
    }

    private fun names(state: NodeUiState): Map<String, String> {
        val seen = state.history.items.filter { it.clientName.isNotEmpty() }.associate { it.clientId to it.clientName }
        return seen + state.clients.items.associate { it.id to it.name }
    }

    private fun line(line: HistoryLine, names: Map<String, String>, nowMillis: Long): Row = NodeRow.Entry(
        key = "line:${line.sequence}",
        title = title(line),
        subtitle = listOfNotNull(origin(line, nowMillis), target(line, names), reason(line)).joinToString("\n"),
        value = if (line.isAllowed) null else texts.text(R.string.nodes_history_refused),
        valueTone = Tone.ERROR,
    )

    private fun origin(line: HistoryLine, nowMillis: Long): String =
        texts.context.joinMeta(listOfNotNull(line.clientName.ifEmpty { null }, texts.moment(line.atMillis, nowMillis)))

    private fun target(line: HistoryLine, names: Map<String, String>): String? {
        val id = line.targetClientId.takeIf { it.isNotEmpty() && it != line.clientId } ?: return null
        return texts.text(R.string.nodes_history_for, names[id] ?: id.take(SHORT_ID))
    }

    private fun reason(line: HistoryLine): String? =
        if (line.isAllowed) null else texts.text(texts.refusal(line.denial))

    private fun title(line: HistoryLine): String {
        val span = line.seconds.takeIf { it > 0 }?.let { texts.duration(it.seconds) }
        val app = line.appId.ifEmpty { null }?.let(texts::app)
        return texts.context.joinMeta(listOfNotNull(texts.text(actionText(line.action)), app, span))
    }

    private fun more(history: Listing<HistoryLine>): List<Row> {
        if (history.next == 0L) return emptyList()
        val button = NodeRow.Button(
            key = "more",
            text = texts.text(R.string.nodes_history_more),
            kind = ButtonKind.SIDE,
            intent = NodeIntent.MoreHistory,
            isBusy = history.isLoading,
        )
        return listOf(button)
    }

    private fun actionText(action: AuditAction): Int = ACTIONS[action] ?: R.string.nodes_action_other

    private companion object {
        const val SHORT_ID = 8

        val ACTIONS = mapOf(
            AuditAction.AUDIT_ACTION_ENROL to R.string.nodes_action_enrol,
            AuditAction.AUDIT_ACTION_OPEN_GRANT to R.string.nodes_action_open,
            AuditAction.AUDIT_ACTION_RENEW_GRANT to R.string.nodes_action_renew,
            AuditAction.AUDIT_ACTION_CLOSE_GRANT to R.string.nodes_action_close,
            AuditAction.AUDIT_ACTION_EXPIRE_GRANT to R.string.nodes_action_expire,
            AuditAction.AUDIT_ACTION_REVOKE_CLIENT to R.string.nodes_action_revoke,
            AuditAction.AUDIT_ACTION_LOCK to R.string.nodes_action_lock,
            AuditAction.AUDIT_ACTION_UNLOCK to R.string.nodes_action_unlock,
            AuditAction.AUDIT_ACTION_OPEN_APP to R.string.nodes_action_connect,
            AuditAction.AUDIT_ACTION_TASK to R.string.nodes_action_task,
            AuditAction.AUDIT_ACTION_REPLACE_APPROVAL_KEY to R.string.nodes_action_key,
        )
    }
}
