package dev.proflyder.home.feature.push

import dev.proflyder.home.core.data.SyncEntity
import dev.proflyder.home.core.data.SyncOp
import dev.proflyder.home.core.data.SyncSignal
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PushPayloadsTest {
    @Test
    fun aMarkdownNotificationIsShownAsPlainText() {
        val message = PushPayloads.decode(PushFixtures.markdownNotify, null, null) as PushMessage.Notify
        assertEquals(PushFixtures.PLAIN_TITLE, message.title)
        assertEquals(PushFixtures.PLAIN_BODY, message.body)
    }

    @Test
    fun aSyncDataMessageBecomesASyncSignalWithoutContent() {
        val message = PushPayloads.decode(
            data = mapOf("type" to "sync", "entity" to "reminders", "op" to "delete", "id" to " r-1 "),
            notificationTitle = null,
            notificationBody = null,
        )
        assertEquals(PushMessage.Sync(SyncSignal.Changed(SyncEntity.REMINDERS, SyncOp.DELETE, "r-1")), message)
    }

    @Test
    fun anUnknownSyncEntityIsDropped() {
        val message = PushPayloads.decode(
            data = mapOf("type" to "sync", "entity" to "secrets", "op" to "upsert"),
            notificationTitle = null,
            notificationBody = null,
        )
        assertEquals(null, message)
    }

    @Test
    fun aFindDataMessageIsDecodedWithItsReason() {
        val message = PushPayloads.decode(
            data = mapOf("type" to "phone_find", "reason" to "  Рикардо  "),
            notificationTitle = null,
            notificationBody = null,
        )
        assertEquals(PushMessage.Find("Рикардо"), message)
    }

    @Test
    fun aFindMessageWinsOverANotificationBlock() {
        val message = PushPayloads.decode(
            data = mapOf("type" to "phone_find"),
            notificationTitle = "ignored",
            notificationBody = "ignored",
        )
        assertEquals(PushMessage.Find(""), message)
    }

    @Test
    fun aNotificationCarriesTheDeepLink() {
        val message = PushPayloads.decode(
            data = mapOf("type" to "phone_notify", "deepLink" to "home://alarms", "notificationId" to "n-1"),
            notificationTitle = "Дом",
            notificationBody = "Дверь открыта",
        )
        assertEquals(
            PushMessage.Notify("Дом", "Дверь открыта", PushDeepLink("alarms"), null, "n-1"),
            message,
        )
    }

    @Test
    fun theDataBlockOverridesTheNotificationBlock() {
        val message = PushPayloads.decode(
            data = mapOf("title" to "Из данных", "body" to "Текст"),
            notificationTitle = "Из notification",
            notificationBody = "Другой текст",
        )
        assertEquals(PushMessage.Notify("Из данных", "Текст", null, null), message)
    }

    @Test
    fun foreignDeepLinksAndEmptyBodiesAreRejected() {
        val foreign = PushPayloads.decode(
            data = mapOf("deepLink" to "https://example.test/x"),
            notificationTitle = "Дом",
            notificationBody = "Текст",
        )
        assertEquals(PushMessage.Notify("Дом", "Текст", null, null), foreign)
        assertNull(PushPayloads.decode(emptyMap(), null, null))
        assertNull(PushPayloads.decode(emptyMap(), "Дом", " "))
    }

    @Test
    fun longTextIsCutToTheDisplayBound() {
        val message = PushPayloads.decode(
            data = mapOf("title" to "a".repeat(500), "body" to "b".repeat(900)),
            notificationTitle = null,
            notificationBody = null,
        ) as PushMessage.Notify
        assertEquals(PushPayloads.MAX_TITLE_CHARS, message.title.length)
        assertEquals(PushPayloads.MAX_BODY_CHARS, message.body.length)
    }

    @Test
    fun everyKindOfAgentSignalIsDecodedWithoutText() = AgentSignalKind.entries.forEach { kind ->
        val expected = AgentSignal(kind, NODE_ID, REF, occurredAtMillis = 1_766_600_000_000)

        assertEquals(PushMessage.Agent(expected), agentSignal("kind" to kind.wire, "title" to "ignored", "body" to "ignored"))
    }

    @Test
    fun aDamagedAgentSignalIsDropped() {
        val damages = listOf(
            "v" to "2",
            "v" to "",
            "kind" to "shutdown",
            "node_id" to NODE_ID.dropLast(1),
            "node_id" to NODE_ID.uppercase(),
            "node_id" to "../" + NODE_ID.drop(3),
            "ref" to REF + "0",
            "ref" to REF.uppercase(),
            "occurred_at_unix_ms" to "0",
            "occurred_at_unix_ms" to "-1",
            "occurred_at_unix_ms" to "soon",
        )
        damages.forEach { damage -> assertNull("$damage", agentSignal(damage)) }
        assertNull(PushPayloads.decode(mapOf("type" to "agent_signal"), "Title", "Body"))
    }

    private fun agentSignal(vararg changes: Pair<String, String>): PushMessage? {
        val valid = mapOf(
            "type" to "agent_signal",
            "v" to "1",
            "kind" to AgentSignalKind.FINISHED.wire,
            "node_id" to NODE_ID,
            "ref" to REF,
            "occurred_at_unix_ms" to "1766600000000",
        )
        return PushPayloads.decode(valid + changes, null, null)
    }

    private companion object {
        const val NODE_ID = "terbsqxiscacsqnk2cprz42c6qzyhn2z"
        const val REF = "0123456789abcdef0123456789abcdef"
    }
}
