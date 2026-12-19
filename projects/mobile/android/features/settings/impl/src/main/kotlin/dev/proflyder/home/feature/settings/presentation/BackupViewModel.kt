package dev.proflyder.home.feature.settings.presentation

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.settings.AppDataBackup
import dev.proflyder.home.core.settings.BackupOutcome
import dev.proflyder.home.core.ui.ViewModelSource
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.launch

internal data class BackupUiState(val busy: Boolean = false)

internal sealed interface BackupIntent {
    data class Export(val uri: String) : BackupIntent

    data class Import(val uri: String) : BackupIntent
}

internal sealed interface BackupEvent {
    data class Finished(val outcome: BackupOutcome) : BackupEvent
}

@Inject
internal class BackupViewModel(
    private val backup: AppDataBackup,
) : StateViewModel<BackupUiState, BackupIntent, BackupEvent>(BackupUiState()) {
    override fun handle(intent: BackupIntent) {
        when (intent) {
            is BackupIntent.Export -> run { backup.exportTo(intent.uri) }
            is BackupIntent.Import -> run { backup.importFrom(intent.uri) }
        }
    }

    private fun run(operation: suspend () -> BackupOutcome) {
        if (state.value.busy) return
        updateState { copy(busy = true) }
        viewModelScope.launch {
            val outcome = operation()
            updateState { copy(busy = false) }
            emit(BackupEvent.Finished(outcome))
        }
    }
}

@ContributesIntoMap(AppScope::class, binding = binding<ViewModelSource>())
@ClassKey(BackupViewModel::class)
@Inject
class BackupViewModelSource internal constructor(
    private val viewModel: () -> BackupViewModel,
) : ViewModelSource {
    override fun create(): ViewModel = viewModel()
}
