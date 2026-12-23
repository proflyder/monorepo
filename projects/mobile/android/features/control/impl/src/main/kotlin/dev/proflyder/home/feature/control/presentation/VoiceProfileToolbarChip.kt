package dev.proflyder.home.feature.control.presentation

import android.view.LayoutInflater
import android.view.View
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.isVisible
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.google.android.material.button.MaterialButton
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.navigation.AppChromeState
import dev.proflyder.home.core.navigation.Navigator
import dev.proflyder.home.core.navigation.ToolbarContribution
import dev.proflyder.home.core.navigation.ToolbarSlots
import dev.proflyder.home.feature.control.ControlListDestination
import dev.proflyder.home.feature.control.VoiceProfileState
import dev.proflyder.home.feature.control.VoiceProfileSwitch
import dev.proflyder.home.feature.control.di.ControlFeatureScope
import dev.proflyder.home.feature.control.impl.R
import dev.proflyder.home.core.presentation.LeaseRelease
import dev.proflyder.home.core.ui.FailureNoticePolicyProvider
import dev.proflyder.home.core.ui.NoticeKind
import dev.proflyder.home.core.ui.Notices
import dev.proflyder.home.core.ui.userMessage
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

@ContributesIntoSet(AppScope::class, binding = binding<ToolbarContribution>())
@Inject
class VoiceProfileToolbarChip internal constructor(
    private val scope: ControlFeatureScope,
) : ToolbarContribution {
    override val order: Int = 0

    override fun attach(activity: AppCompatActivity, slots: ToolbarSlots, navigator: Navigator) {
        val chip = LayoutInflater.from(slots.start.context)
            .inflate(R.layout.control_profile_chip, slots.start, false) as MaterialButton
        slots.start.addView(chip)
        val lease = scope.acquire()
        activity.lifecycle.addObserver(LeaseRelease(lease))
        val profiles = lease.graph.voiceProfile
        chip.setOnClickListener { activity.lifecycleScope.launch { switch(profiles).failureOrNull()?.let(activity::showFailure) } }
        activity.lifecycleScope.launch {
            activity.repeatOnLifecycle(Lifecycle.State.STARTED) {
                profileWhileShown(profiles, navigator.chrome).collect { render(chip, it) }
            }
        }
    }

    private suspend fun switch(profiles: VoiceProfileSwitch): Outcome<Unit> =
        profiles.profile.first()?.let { profiles.setWork(!it.work) } ?: Outcome.Success(Unit)

    private fun render(chip: MaterialButton, profile: VoiceProfileState?) {
        chip.isVisible = profile != null
        profile ?: return
        chip.setText(if (profile.work) R.string.control_profile_work else R.string.control_profile_personal)
        chip.contentDescription = chip.context.getString(R.string.control_profile_chip, chip.text)
        chip.isEnabled = profile.available
    }
}

@OptIn(ExperimentalCoroutinesApi::class)
internal fun profileWhileShown(profiles: VoiceProfileSwitch, chrome: Flow<AppChromeState>): Flow<VoiceProfileState?> = chrome
    .map { it.tabId == ControlListDestination.featureId && !it.overlay }
    .distinctUntilChanged()
    .flatMapLatest { shown -> if (shown) profiles.profile else flowOf(null) }

private fun AppCompatActivity.showFailure(failure: RemoteFailure) {
    val policy = (this as? FailureNoticePolicyProvider)?.failureNoticePolicy
    if (policy?.shouldShow(failure) == false) return
    Notices.show(findViewById<View>(android.R.id.content), failure.userMessage(this), NoticeKind.Error, long = true)
}
