package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.GrantStatement
import agenthub.proto.channel.v1.Role
import dev.proflyder.home.core.devicekey.PromptText
import dev.proflyder.home.feature.nodes.impl.R
import kotlin.time.Duration.Companion.seconds

internal class ApprovalTexts(private val texts: NodeTexts) {
    fun of(nodeName: String, statement: GrantStatement, nameOf: (String) -> String) = PromptText(
        title = texts.text(title(statement)),
        subtitle = nodeName,
        cancel = texts.text(dev.proflyder.home.core.designsystem.R.string.ds_action_cancel),
        description = description(statement, nameOf),
    )

    private fun title(statement: GrantStatement): Int = when (statement.action) {
        GrantAction.GRANT_ACTION_REVOKE_CLIENT -> R.string.nodes_revoke
        else -> if (statement.role == Role.ROLE_ASSISTANT) assistantTitle(statement.action) else accessTitle(statement.action)
    }

    private fun accessTitle(action: GrantAction): Int = when (action) {
        GrantAction.GRANT_ACTION_RENEW -> R.string.nodes_renew_access
        GrantAction.GRANT_ACTION_CLOSE -> R.string.nodes_close_access
        else -> R.string.nodes_open_access
    }

    private fun assistantTitle(action: GrantAction): Int = when (action) {
        GrantAction.GRANT_ACTION_RENEW -> R.string.nodes_renew_tasks
        GrantAction.GRANT_ACTION_CLOSE -> R.string.nodes_close_tasks
        else -> R.string.nodes_open_tasks
    }

    private fun description(statement: GrantStatement, nameOf: (String) -> String): String {
        val target = statement.targetClientId.takeIf { it != statement.clientId }
        return listOfNotNull(
            target?.let { texts.text(R.string.nodes_prompt_client, nameOf(it)) },
            statement.appId.ifEmpty { null }?.let { texts.text(R.string.nodes_prompt_app, texts.app(it)) },
            texts.text(R.string.nodes_prompt_role, texts.text(scope(statement.role))),
            term(statement)?.let { texts.text(R.string.nodes_prompt_duration, it) },
        ).joinToString("\n")
    }

    private fun term(statement: GrantStatement): String? {
        if (statement.untilRevoked) return texts.text(R.string.nodes_prompt_until_revoked)
        return statement.durationS.takeIf { it > 0 }?.let { texts.exactDuration(it.seconds) }
    }

    private fun scope(role: Role): Int = when (role) {
        Role.ROLE_OWNER -> R.string.nodes_scope_owner
        Role.ROLE_VIEWER -> R.string.nodes_scope_viewer
        Role.ROLE_ASSISTANT -> R.string.nodes_scope_assistant
        else -> R.string.nodes_role_unknown
    }
}
