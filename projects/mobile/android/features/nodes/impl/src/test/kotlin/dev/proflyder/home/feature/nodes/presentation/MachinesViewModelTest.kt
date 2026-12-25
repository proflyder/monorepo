package dev.proflyder.home.feature.nodes.presentation

import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.feature.nodes.NodeFixtures
import dev.proflyder.home.feature.nodes.NodesHarness
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.stopAndWait
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class MachinesViewModelTest {
    private val harness = NodesHarness(NodeFixtures.record(), NodeFixtures.record(2, "laptop"))
    private val viewModel by lazy { MachinesViewModel(harness.board, harness.clock) }

    @Before
    fun setUp() = Dispatchers.setMain(Dispatchers.Unconfined)

    @After
    fun tearDown() {
        viewModel.visibility.stopped()
        stopAndWait(viewModel.viewModelScope)
        harness.close()
        Dispatchers.resetMain()
    }

    @Test
    fun machinesAreReadOnlyWhileTheScreenIsVisible() = runBlocking {
        state { it.nodes?.size == 2 }
        assertTrue(harness.gateway.calls.isEmpty())

        viewModel.visibility.started()

        state { state -> state.nodes.orEmpty().all { it.live.reading != null } }
        assertEquals(listOf("read", "read"), harness.gateway.calls)
    }

    @Test
    fun stopAllAsksFirstAndNamesWhatDidNotStop() = runBlocking {
        harness.gateway.locking = { if (it.name == "laptop") HubResult.Failed(HubFailure.UNREACHABLE) else HubResult.Success(Unit) }
        viewModel.dispatch(MachinesIntent.AskStopAll)
        assertEquals(MachinesEvent.ConfirmStop, event())
        assertTrue(harness.gateway.calls.isEmpty())

        viewModel.dispatch(MachinesIntent.StopAll)
        assertEquals(listOf("laptop"), state { it.notStopped.isNotEmpty() }.notStopped)

        harness.gateway.locking = { HubResult.Success(Unit) }
        viewModel.dispatch(MachinesIntent.StopAll)
        assertEquals(MachinesEvent.AllStopped, event())
        assertEquals(emptyList<String>(), viewModel.state.value.notStopped)
    }

    @Test
    fun refreshingAndNavigation() = runBlocking {
        viewModel.dispatch(MachinesIntent.Refresh)
        state { !it.isRefreshing && it.nodes.orEmpty().any { node -> node.live.reading != null } }
        viewModel.dispatch(MachinesIntent.Add)
        assertEquals(MachinesEvent.OpenRoute(Route.Link(NodesRoutes.ENROL)), event())
        viewModel.dispatch(MachinesIntent.Open(NodeFixtures.nodeId()))
        assertEquals(MachinesEvent.OpenRoute(Route.Link(NodesRoutes.node(NodeFixtures.nodeId()))), event())
    }

    private suspend fun event(): MachinesEvent = withTimeout(NodesHarness.LIMIT) { viewModel.events.first() }

    private suspend fun state(isReached: (MachinesUiState) -> Boolean): MachinesUiState =
        withTimeout(NodesHarness.LIMIT) { viewModel.state.first(isReached) }
}
