package dev.proflyder.home.core.network

import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.endpoint.EndpointParseResult
import dev.proflyder.home.core.endpoint.ServerEndpoint
import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.model.AssistantDirectory
import dev.proflyder.home.core.model.AssistantInstance
import dev.proflyder.home.core.model.AssistantSelectionStore
import dev.proflyder.home.core.model.Outcome
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test

class AssistantInstancesTest {
    private lateinit var server: MockWebServer
    private val selected = SelectedAssistant()

    @Before
    fun setUp() {
        server = MockWebServer().apply { start() }
    }

    @After
    fun tearDown() = server.shutdown()

    private class Store(config: ConnectionConfig) : ConnectionSettingsStore {
        override val config: StateFlow<ConnectionConfig> = MutableStateFlow(config)
        override val tokenStatus: StateFlow<TokenStatus> = MutableStateFlow(TokenStatus.AVAILABLE)
        override suspend fun updateToken(bearerToken: String?): Outcome<Unit> = Outcome.Success(Unit)
    }

    private fun endpoint(): ServerEndpoint =
        (ServerEndpoint.parse(server.url("/").toString().removeSuffix("/")) as EndpointParseResult.Valid).endpoint

    private fun http() = testHttp(
        Store(ConnectionConfig(endpoint = endpoint(), controlEndpoint = endpoint(), bearerToken = "tok-1")),
        assistant = selected,
    )

    private fun fixture(): String =
        checkNotNull(javaClass.getResource("/fixtures/assistants/instances.json")).readText()

    @Test
    fun directoryKeepsServerTitlesAndDropsBrokenEntries() = runBlocking {
        server.enqueue(MockResponse().setBody(fixture()))
        val directory = (HttpAssistantDirectoryClient(http()).directory() as Outcome.Success).value
        assertEquals("/v1/instances", server.takeRequest().path)
        assertEquals(
            AssistantDirectory(
                "personal",
                listOf(AssistantInstance("personal", "Личный"), AssistantInstance("work", "Рабочий")),
            ),
            directory,
        )
    }

    @Test
    fun selectionTravelsOnlyWithAssistantRequests() = runBlocking {
        val http = http()
        val switch = LiveAssistantSwitch(HttpAssistantDirectoryClient(http), selected, CoroutineScope(Dispatchers.IO), MemorySelection())
        server.enqueue(MockResponse().setBody(fixture()))
        switch.refresh()
        val loaded = withTimeout(TIMEOUT) { switch.choice.first { it.instances.isNotEmpty() } }
        assertEquals("personal", loaded.selectedId)
        assertNull(server.takeRequest().getHeader(AssistantInstanceInterceptor.HEADER))
        switch.select("work")
        switch.select("unknown")
        assertEquals("work", switch.choice.value.selectedId)
        server.enqueue(MockResponse().setBody(checkNotNull(javaClass.getResource("/fixtures/assistant/agents.json")).readText()))
        HttpAssistantPanelClient(http).agents()
        assertEquals("work", server.takeRequest().getHeader(AssistantInstanceInterceptor.HEADER))
        server.enqueue(MockResponse().setBody(fixture()))
        HttpAssistantDirectoryClient(http).directory()
        assertNull(server.takeRequest().getHeader(AssistantInstanceInterceptor.HEADER))
    }

    @Test
    fun aVanishedSelectionFallsBackToTheServerDefault() = runBlocking {
        val switch = LiveAssistantSwitch(
            FixedDirectory(AssistantDirectory("personal", listOf(AssistantInstance("personal", "Личный")))),
            selected,
            CoroutineScope(Dispatchers.IO),
            MemorySelection(),
        )
        switch.refresh()
        val choice = withTimeout(TIMEOUT) { switch.choice.first { it.instances.isNotEmpty() } }
        assertEquals(AssistantChoice(listOf(AssistantInstance("personal", "Личный")), "personal", "personal"), choice)
        assertEquals(false, choice.switchable)
        assertEquals("personal", selected.id.value)
    }

    @Test
    fun theSavedSelectionSurvivesARestart() = runBlocking {
        val saved = MemorySelection()
        val directory = FixedDirectory(
            AssistantDirectory("personal", listOf(AssistantInstance("personal", "Личный"), AssistantInstance("work", "Рабочий"))),
        )
        val first = LiveAssistantSwitch(directory, SelectedAssistant(), CoroutineScope(Dispatchers.IO), saved)
        first.refresh()
        withTimeout(TIMEOUT) { first.choice.first { it.instances.isNotEmpty() } }
        first.select("work")
        withTimeout(TIMEOUT) { saved.value.first { it == "work" } }
        val restartedSelection = SelectedAssistant()
        val restarted = LiveAssistantSwitch(directory, restartedSelection, CoroutineScope(Dispatchers.IO), saved)
        restarted.refresh()
        val choice = withTimeout(TIMEOUT) { restarted.choice.first { it.instances.isNotEmpty() } }
        assertEquals("work", choice.selectedId)
        assertEquals("work", restartedSelection.id.value)
    }

    private class MemorySelection : AssistantSelectionStore {
        val value = MutableStateFlow<String?>(null)

        override suspend fun load(): String? = value.value

        override suspend fun save(id: String) {
            value.value = id
        }
    }

    private class FixedDirectory(private val directory: AssistantDirectory) : AssistantDirectoryClient {
        override suspend fun directory(): Outcome<AssistantDirectory> = Outcome.Success(directory)
    }

    private companion object {
        const val TIMEOUT = 5_000L
    }
}
