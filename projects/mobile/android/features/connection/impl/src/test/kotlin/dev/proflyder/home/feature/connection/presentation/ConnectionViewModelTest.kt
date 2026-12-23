package dev.proflyder.home.feature.connection.presentation

import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.RemoteConnectionState
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.SchedulerStatus
import dev.proflyder.home.core.model.StorageReason
import dev.proflyder.home.feature.connection.ConnectionRepository
import dev.proflyder.home.feature.connection.TokenUpdate
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ConnectionViewModelTest {
    private class FakeRepository : ConnectionRepository {
        val updates = mutableListOf<TokenUpdate>()
        var failure: RemoteFailure? = null
        override val config = MutableStateFlow(ConnectionConfig(bearerToken = "tok-1"))
        override val tokenStatus = MutableStateFlow(TokenStatus.AVAILABLE)
        override val remoteConfig = MutableStateFlow<RemoteConnectionState>(RemoteConnectionState.Missing)

        override suspend fun saveToken(update: TokenUpdate): Outcome<ConnectionConfig> {
            updates += update
            failure?.let { return Outcome.Failure(it) }
            if (update == TokenUpdate.Clear) tokenStatus.value = TokenStatus.ABSENT
            return Outcome.Success(config.value)
        }

        override suspend fun refreshRemoteConfig(): Outcome<Unit> = Outcome.Success(Unit)

        override suspend fun testConnection(): Outcome<SchedulerStatus> = Outcome.Failure(RemoteFailure.Timeout)
    }

    private val repository = FakeRepository()

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun aConfirmedRemovalClearsTheTokenAtOnce() = runTest {
        val viewModel = ConnectionViewModel(repository)

        viewModel.dispatch(ConnectionIntent.ClearToken)
        assertTrue(repository.updates.isEmpty())

        viewModel.dispatch(ConnectionIntent.ClearTokenConfirmed)
        assertEquals(listOf<TokenUpdate>(TokenUpdate.Clear), repository.updates)
        assertEquals(TokenStatus.ABSENT, viewModel.state.first().tokenStatus)
        assertFalse(viewModel.state.first().busy)
    }

    @Test
    fun aDeclinedRemovalIsForgottenByTheNextTest() = runTest {
        val viewModel = ConnectionViewModel(repository)

        viewModel.dispatch(ConnectionIntent.ClearToken)
        viewModel.dispatch(ConnectionIntent.Test)

        assertEquals(listOf<TokenUpdate>(TokenUpdate.Keep), repository.updates)
    }

    @Test
    fun aFailedRemovalIsReported() = runTest {
        val viewModel = ConnectionViewModel(repository)
        val failure = RemoteFailure.Storage(StorageReason.SETTINGS_WRITE)
        repository.failure = failure

        viewModel.dispatch(ConnectionIntent.ClearTokenConfirmed)

        assertEquals(failure, viewModel.state.first().error)
        assertFalse(viewModel.state.first().busy)
    }
}
