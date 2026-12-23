package dev.proflyder.home.feature.chat.data

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.model.AssistantInstance
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.network.ChatClient
import dev.proflyder.home.core.network.ChatClients
import dev.proflyder.home.core.network.RouteGate
import dev.proflyder.home.feature.chat.ChatFixtures
import dev.proflyder.home.feature.chat.presentation.FakeAssistantSwitch
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ChatComponentsTest {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val store: DataStore<Preferences> = PreferenceDataStoreFactory.create(scope = scope) {
        File(RuntimeEnvironment.getApplication().filesDir, "chat-${System.nanoTime()}.preferences_pb")
    }
    private val personal = FakeChatClient()
    private val work = FakeChatClient()
    private val gate = CompletableDeferred<Unit>()
    private val switch = FakeAssistantSwitch().apply { choice.value = choiceOf("personal") }

    @After
    fun tearDown() = scope.cancel()

    @Test
    fun aQueuedMessageStaysWithItsAssistantAfterASwitch() = runBlocking {
        personal.sendResults += Outcome.Failure(RemoteFailure.Offline("no network"))
        val components = components()
        components.repository(ConversationKey("personal", SPEAKER)).send("Personal", null)
        awaitUntil { personal.sentIds.size == 1 }
        switch.choice.value = choiceOf("work")
        components.repository(ConversationKey("work", SPEAKER)).refresh()
        gate.complete(Unit)
        awaitUntil { personal.sentIds.size == 2 }
        assertTrue(work.sentIds.isEmpty())
    }

    @Test
    fun aQueueSavedBeforeInstancesGoesToTheDefaultAssistantOnly() = runBlocking {
        val shared = stringPreferencesKey("chat_outbox_$SPEAKER")
        val saved = Outgoing("saved", "From the queue", null, ChatFixtures.NOON)
        store.edit { it[shared] = OutboxCodec.encode(listOf(saved.toRecord())) }
        val components = components()
        gate.complete(Unit)
        components.repository(ConversationKey("work", SPEAKER)).refresh()
        components.repository(ConversationKey("personal", SPEAKER)).refresh()
        awaitUntil { personal.sentIds == listOf("saved") }
        awaitUntil { store.data.first().asMap().isEmpty() }
        assertTrue(work.sentIds.isEmpty())
    }

    @Test
    fun aDeletedSessionLeavesNoQueue() = runBlocking {
        val key = stringPreferencesKey("chat_outbox/personal/s_trip")
        store.edit { it[key] = OutboxCodec.encode(listOf(Outgoing("c", "Hello", null, ChatFixtures.NOON).toRecord())) }
        components().sessionActions.perform("personal", SessionAction.Delete("s_trip"))
        assertEquals(emptyMap<Preferences.Key<*>, Any>(), store.data.first().asMap())
    }

    private fun components() = ChatComponents(
        client = personal,
        instanceClients = Clients(),
        dataStore = store,
        scope = scope,
        routeGate = Gate(),
        assistants = switch,
        context = RuntimeEnvironment.getApplication(),
    )

    private fun choiceOf(selected: String) = AssistantChoice(
        listOf(AssistantInstance("personal", "Personal"), AssistantInstance("work", "Work")),
        selected,
        "personal",
    )

    private suspend fun awaitUntil(condition: suspend () -> Boolean) = withTimeout(LIMIT_MILLIS) {
        while (!condition()) delay(STEP_MILLIS)
    }

    private inner class Clients : ChatClients {
        override fun forInstance(instance: String): ChatClient = if (instance == "work") work else personal
    }

    private inner class Gate : RouteGate {
        override suspend fun await() = gate.await()
    }

    private companion object {
        const val SPEAKER = "speaker"
        const val LIMIT_MILLIS = 10_000L
        const val STEP_MILLIS = 20L
    }
}
