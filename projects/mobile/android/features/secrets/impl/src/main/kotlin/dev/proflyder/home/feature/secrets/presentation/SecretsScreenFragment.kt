package dev.proflyder.home.feature.secrets.presentation

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.view.LayoutInflater
import android.view.ViewGroup
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.view.isInvisible
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.renderSlice
import dev.proflyder.home.core.ui.SecureScreen
import dev.proflyder.home.core.ui.ViewBinding
import dev.proflyder.home.feature.secrets.data.SecretsUnlockSession

internal abstract class SecretsScreenFragment<VB : ViewBinding, S : Any, I : Any, E : Any>(
    inflateBinding: (LayoutInflater, ViewGroup?, Boolean) -> VB,
) : ScreenFragment<VB, S, I, E>(inflateBinding) {
    protected abstract val unlock: SecretsUnlockSession

    private val deviceAuth by lazy { DeviceAuth(requireActivity()) }

    private val credentials: ActivityResultLauncher<Intent> =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            finishUnlock(result.resultCode == Activity.RESULT_OK)
        }

    override fun onScreenCreate(savedInstanceState: Bundle?) {
        super.onScreenCreate(savedInstanceState)
        lifecycle.addObserver(SecureScreen(requireActivity().window))
    }

    final override fun onViewReady(binding: VB, savedInstanceState: Bundle?) {
        onSecretsViewReady(binding)
        viewLifecycleOwner.renderSlice(unlock.unlocked, { it }, ::renderUnlocked)
        binding.root.post(::askWhenLocked)
    }

    private fun askWhenLocked() {
        if (view != null && !unlock.unlocked.value) requestUnlock()
    }

    protected abstract fun onSecretsViewReady(binding: VB)

    protected open fun renderUnlocked(unlocked: Boolean) {
        binding.root.isInvisible = !unlocked
    }

    protected open fun onUnlockDenied() = navigate(Route.Back)

    protected fun requestUnlock() = deviceAuth.authenticate(credentials = ::launchCredentials, result = ::finishUnlock)

    private fun launchCredentials(intent: Intent) {
        runCatching { credentials.launch(intent) }.onFailure { finishUnlock(false) }
    }

    private fun finishUnlock(granted: Boolean) {
        if (granted) unlock.unlock() else onUnlockDenied()
    }

    override fun onDestroy() {
        deviceAuth.cancel()
        super.onDestroy()
    }
}
