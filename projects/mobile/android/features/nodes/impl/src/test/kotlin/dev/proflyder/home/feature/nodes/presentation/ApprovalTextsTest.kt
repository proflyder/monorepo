package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.GrantStatement
import agenthub.proto.channel.v1.Role
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodeFixtures.ASSISTANT_APP_ID
import dev.proflyder.home.feature.nodes.NodeFixtures.HOUR
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import kotlin.time.Duration.Companion.seconds
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "en")
class ApprovalTextsTest {
    private val texts = NodeTexts(RuntimeEnvironment.getApplication())

    @Test
    fun ownAccessAndAssistantTasksHaveDifferentNames() {
        assertEquals("Open access", title(Role.ROLE_OWNER, GrantAction.GRANT_ACTION_OPEN))
        assertEquals("Allow assistant tasks", title(Role.ROLE_ASSISTANT, GrantAction.GRANT_ACTION_OPEN))
        assertEquals("Extend assistant tasks", title(Role.ROLE_ASSISTANT, GrantAction.GRANT_ACTION_RENEW))
        assertEquals("End assistant tasks", title(Role.ROLE_ASSISTANT, GrantAction.GRANT_ACTION_CLOSE))
        assertEquals("Remove client", title(Role.ROLE_ASSISTANT, GrantAction.GRANT_ACTION_REVOKE_CLIENT))
    }

    @Test
    fun theDescriptionNamesClientAppScopeAndTime() {
        val own = "App: T3 Code\nAllows: full access of the owner\nDuration: 1 h"
        assertEquals(own, description(statement(Role.ROLE_OWNER)))
        val tasks = "Client: home\nApp: t3-assistant\nAllows: only the assistant’s own tasks\nDuration: until revoked"
        assertEquals(tasks, description(assistantStatement()))
    }

    @Test
    fun theTimeIsExact() {
        val spans = mapOf(
            1 to "1 s",
            90 to "1 min 30 s",
            8 * HOUR to "8 h",
            2 * 24 * HOUR + HOUR + 60 to "2 d 1 h 1 min",
            30 * 24 * HOUR - 1 to "29 d 23 h 59 min 59 s",
        )
        spans.forEach { (seconds, text) -> assertEquals(text, texts.exactDuration(seconds.seconds)) }
    }

    private fun title(role: Role, action: GrantAction): String =
        prompt(statement(role).toBuilder().setAction(action).build()).title.toString()

    private fun description(statement: GrantStatement): String = prompt(statement).description.toString()

    private fun prompt(statement: GrantStatement) = ApprovalTexts(texts).of("studio", statement) { "home" }

    companion object {
        fun statement(role: Role): GrantStatement = GrantStatement.newBuilder()
            .setAction(GrantAction.GRANT_ACTION_OPEN)
            .setClientId(NodeFixtures.clientId)
            .setTargetClientId(NodeFixtures.clientId)
            .setAppId(T3_APP_ID)
            .setRole(role)
            .setDurationS(HOUR)
            .build()

        fun assistantStatement(): GrantStatement = statement(Role.ROLE_ASSISTANT).toBuilder()
            .setTargetClientId(NodeFixtures.ASSISTANT_ID)
            .setAppId(ASSISTANT_APP_ID)
            .setDurationS(0)
            .setUntilRevoked(true)
            .build()
    }
}
