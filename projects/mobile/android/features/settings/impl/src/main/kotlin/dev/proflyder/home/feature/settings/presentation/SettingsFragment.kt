package dev.proflyder.home.feature.settings.presentation

import android.net.Uri
import android.os.Bundle
import android.view.View
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.view.isVisible
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.screenViewModel
import dev.proflyder.home.core.settings.BackupOutcome
import dev.proflyder.home.feature.settings.impl.R
import dev.proflyder.home.feature.settings.impl.databinding.FragmentSettingsBinding

internal class SettingsFragment :
    ScreenFragment<FragmentSettingsBinding, SettingsUiState, SettingsIntent, SettingsEvent>(
        FragmentSettingsBinding.Companion::inflate,
    ) {
    override val viewModel: SettingsViewModel by screenViewModel()
    private val backup: BackupViewModel by screenViewModel()
    private lateinit var exportFile: ActivityResultLauncher<String>
    private lateinit var importFile: ActivityResultLauncher<Array<String>>

    override fun onScreenCreate(savedInstanceState: Bundle?) {
        exportFile = registerForActivityResult(ActivityResultContracts.CreateDocument(BACKUP_MIME)) { uri ->
            uri?.let { backup.dispatch(BackupIntent.Export(it.toString())) }
        }
        importFile = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
            uri?.let { backup.dispatch(BackupIntent.Import(it.toString())) }
        }
    }

    override fun onViewReady(binding: FragmentSettingsBinding, savedInstanceState: Bundle?) {
        link(binding.settingsConnection, SettingsLink.CONNECTION)
        link(binding.settingsScenarios, SettingsLink.SCENARIOS)
        link(binding.settingsSystem, SettingsLink.SYSTEM)
        link(binding.settingsVpn, SettingsLink.VPN)
        link(binding.settingsNotifications, SettingsLink.NOTIFICATIONS)
        link(binding.settingsAppearance, SettingsLink.APPEARANCE)
        link(binding.settingsDesignSystem, SettingsLink.DESIGN_SYSTEM)
        binding.settingsUpdates.setOnClickListener { dispatch(SettingsIntent.CheckUpdates) }
        binding.settingsBackupExport.setOnClickListener { exportFile.launch(BACKUP_FILE_NAME) }
        binding.settingsBackupImport.setOnClickListener { importFile.launch(arrayOf(BACKUP_MIME, ANY_MIME)) }
        render(backup, BackupUiState::busy, ::renderBackupBusy)
        attach(backup, ::onBackupEvent)
        render(SettingsUiState::designSystemVisible) { binding.settingsDesignSystem.isVisible = it }
        render(SettingsUiState::links) { renderLinks(it) }
        render(SettingsUiState::update, ::renderUpdate)
    }

    override fun onEvent(event: SettingsEvent) {
        when (event) {
            is SettingsEvent.OpenRoute -> navigate(event.route)
        }
    }

    private fun renderLinks(links: Set<SettingsLink>) {
        binding.settingsConnection.isVisible = SettingsLink.CONNECTION in links
        binding.settingsScenarios.isVisible = SettingsLink.SCENARIOS in links
        binding.settingsSystem.isVisible = SettingsLink.SYSTEM in links
        binding.settingsVpn.isVisible = SettingsLink.VPN in links
        binding.settingsNotifications.isVisible = SettingsLink.NOTIFICATIONS in links
        binding.settingsAppearance.isVisible = SettingsLink.APPEARANCE in links
    }

    private fun renderUpdate(row: SettingsUpdateRow) {
        binding.settingsUpdates.isVisible = row.visible
        binding.settingsUpdatesSubtitle.text = updateSubtitle(row)
        binding.settingsUpdatesSubtitle.isVisible = binding.settingsUpdatesSubtitle.text.isNotEmpty()
    }

    private fun updateSubtitle(row: SettingsUpdateRow): String = when (row.status) {
        SettingsUpdateStatus.IDLE -> getString(R.string.settings_updates_version, row.version)
        SettingsUpdateStatus.CHECKING -> getString(R.string.settings_updates_checking, row.version)
        SettingsUpdateStatus.UP_TO_DATE -> getString(R.string.settings_updates_up_to_date, row.version)
        SettingsUpdateStatus.AVAILABLE -> getString(R.string.settings_updates_available, row.latestVersion)
        SettingsUpdateStatus.SIGN_IN_REQUIRED -> getString(R.string.settings_updates_sign_in)
        SettingsUpdateStatus.DOWNLOADING -> getString(R.string.settings_updates_downloading)
        SettingsUpdateStatus.INSTALLING -> getString(R.string.settings_updates_installing)
        SettingsUpdateStatus.OFFLINE -> getString(R.string.settings_updates_offline)
        SettingsUpdateStatus.FAILED -> getString(R.string.settings_updates_failed)
    }

    private fun renderBackupBusy(busy: Boolean) {
        binding.settingsBackupExport.isEnabled = !busy
        binding.settingsBackupImport.isEnabled = !busy
    }

    private fun onBackupEvent(event: BackupEvent) {
        when (event) {
            is BackupEvent.Finished -> showBackupOutcome(event.outcome)
        }
    }

    private fun showBackupOutcome(outcome: BackupOutcome) {
        when (outcome) {
            BackupOutcome.EXPORTED -> showMessage(R.string.settings_backup_exported)
            BackupOutcome.IMPORTED -> showMessage(R.string.settings_backup_imported)
            BackupOutcome.UNREADABLE -> showError(R.string.settings_backup_unreadable)
            BackupOutcome.FAILED -> showError(R.string.settings_backup_failed)
        }
    }

    private fun link(view: View, link: SettingsLink) {
        view.setOnClickListener { dispatch(SettingsIntent.Open(link)) }
    }

    private companion object {
        const val BACKUP_MIME = "application/json"
        const val ANY_MIME = "*/*"
        const val BACKUP_FILE_NAME = "home-settings.json"
    }
}
