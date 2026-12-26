package dev.proflyder.home.feature.nodes.presentation

import android.content.ClipboardManager
import android.content.Intent
import android.os.Bundle
import android.provider.MediaStore
import androidx.core.view.isVisible
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.TextBinder
import dev.proflyder.home.core.presentation.bindText
import dev.proflyder.home.core.presentation.screenViewModel
import dev.proflyder.home.feature.nodes.enrol.EnrolOutcome
import dev.proflyder.home.feature.nodes.enrol.groupedCode
import dev.proflyder.home.feature.nodes.identity.PhoneSupport
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.impl.databinding.FragmentEnrolBinding

internal class EnrolFragment :
    ScreenFragment<FragmentEnrolBinding, EnrolUiState, EnrolIntent, EnrolEvent>(FragmentEnrolBinding.Companion::inflate) {
    override val viewModel: EnrolViewModel by screenViewModel()

    private val texts by lazy { EnrolTexts(NodeTexts(requireContext())) }
    private lateinit var invite: TextBinder

    override fun onViewReady(binding: FragmentEnrolBinding, savedInstanceState: Bundle?) {
        invite = bindText(binding.enrolInvite, EnrolIntent::Edit)
        binding.enrolPaste.setOnClickListener { paste() }
        binding.enrolCamera.setOnClickListener { openCamera() }
        binding.enrolStart.setOnClickListener { dispatch(EnrolIntent.Start) }
        binding.enrolCancel.setOnClickListener { dispatch(EnrolIntent.Cancel) }
    }

    override fun render(state: EnrolUiState) {
        invite.render(state.invite)
        EnrolView(binding, texts).render(state)
    }

    override fun onEvent(event: EnrolEvent) = when (event) {
        is EnrolEvent.OpenRoute -> navigate(event.route)
    }

    private fun paste() {
        val clipboard = requireContext().getSystemService(ClipboardManager::class.java)
        val text = clipboard?.primaryClip?.getItemAt(0)?.coerceToText(requireContext())?.toString()
        text?.let { dispatch(EnrolIntent.Edit(it)) }
    }

    private fun openCamera() {
        runCatching { startActivity(Intent(MediaStore.INTENT_ACTION_STILL_IMAGE_CAMERA)) }
            .onFailure { showError(R.string.nodes_no_camera) }
    }
}

internal class EnrolView(private val binding: FragmentEnrolBinding, private val texts: EnrolTexts) {
    fun render(state: EnrolUiState) = with(binding) {
        val message = texts.message(state)
        enrolMessage.text = message
        enrolMessage.isVisible = message != null
        enrolForm.isVisible = !state.isWorking
        enrolProgress.isVisible = state.isWorking
        enrolCodeGroup.isVisible = state.code != null
        enrolCode.text = state.code?.let(::groupedCode)
        enrolStep.text = texts.step(state)
        enrolStart.isEnabled = state.canStart
    }
}

internal class EnrolTexts(private val texts: NodeTexts) {
    fun step(state: EnrolUiState): String {
        val known = state.knownName
        return when {
            state.code == null -> texts.text(R.string.nodes_enrol_connecting)
            known != null -> texts.text(R.string.nodes_enrol_confirm_key, known)
            else -> texts.text(R.string.nodes_enrol_confirm)
        }
    }

    fun message(state: EnrolUiState): String? = when (state.support) {
        PhoneSupport.OLD_ANDROID -> texts.text(R.string.nodes_support_android)
        PhoneSupport.NO_BIOMETRIC -> texts.text(R.string.nodes_support_biometric)
        PhoneSupport.READY -> state.error?.let(::error)
    }

    private fun error(error: EnrolError): String = when (error) {
        EnrolError.InvalidInvite -> texts.text(R.string.nodes_enrol_invalid)
        is EnrolError.Ended -> outcome(error.outcome)
    }

    private fun outcome(outcome: EnrolOutcome): String = when (outcome) {
        is EnrolOutcome.Refused -> texts.problem(outcome.problem)
        EnrolOutcome.NoKeys -> texts.text(R.string.nodes_enrol_no_keys)
        EnrolOutcome.TooManyNodes -> texts.text(R.string.nodes_enrol_too_many)
        EnrolOutcome.ConnectionLost -> texts.text(R.string.nodes_enrol_lost)
        EnrolOutcome.Expired -> texts.text(R.string.nodes_enrol_expired)
        is EnrolOutcome.Done, EnrolOutcome.NotSaved -> texts.text(R.string.nodes_not_saved)
    }
}
