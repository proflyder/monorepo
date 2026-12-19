package dev.proflyder.home.feature.settings.presentation

import dev.proflyder.home.core.settings.AppDataBackup
import dev.proflyder.home.core.settings.BackupOutcome
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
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
class BackupViewModelTest {
    private class FakeBackup : AppDataBackup {
        val gate = CompletableDeferred<Unit>()
        val calls = mutableListOf<String>()
        var importOutcome = BackupOutcome.IMPORTED

        override suspend fun exportTo(uri: String): BackupOutcome {
            calls += "export:$uri"
            gate.await()
            return BackupOutcome.EXPORTED
        }

        override suspend fun importFrom(uri: String): BackupOutcome {
            calls += "import:$uri"
            gate.await()
            return importOutcome
        }
    }

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun exportIsSingleFlightAndReportsTheOutcome() = runTest(UnconfinedTestDispatcher()) {
        val backup = FakeBackup()
        val viewModel = BackupViewModel(backup)

        viewModel.dispatch(BackupIntent.Export("content://a"))
        viewModel.dispatch(BackupIntent.Import("content://b"))

        assertTrue(viewModel.state.value.busy)
        assertEquals(listOf("export:content://a"), backup.calls)
        backup.gate.complete(Unit)
        assertEquals(BackupEvent.Finished(BackupOutcome.EXPORTED), viewModel.events.first())
        assertFalse(viewModel.state.value.busy)
    }

    @Test
    fun aForeignImportFileIsReported() = runTest(UnconfinedTestDispatcher()) {
        val backup = FakeBackup().apply {
            importOutcome = BackupOutcome.UNREADABLE
            gate.complete(Unit)
        }
        val viewModel = BackupViewModel(backup)

        viewModel.dispatch(BackupIntent.Import("content://b"))

        assertEquals(BackupEvent.Finished(BackupOutcome.UNREADABLE), viewModel.events.first())
    }
}
