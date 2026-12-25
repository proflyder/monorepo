package dev.proflyder.home.feature.secrets.presentation

import androidx.lifecycle.ViewModel
import dev.proflyder.home.core.devicekey.DeviceSignatureFailure
import dev.proflyder.home.core.model.DeviceEnrollment
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.presentation.viewModel
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.proflyder.home.core.ui.ViewModelSource
import dev.proflyder.home.feature.secrets.SecretsRepository
import dev.proflyder.home.feature.secrets.data.SecretsUnlockSession
import dev.proflyder.home.feature.secrets.di.SecretsFeatureScope
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.withContext

internal data class SecretsDeviceUiState(
    val loading: Boolean = true,
    val enrolled: Boolean = false,
    val deviceId: String? = null,
    val enrolledAt: Long = 0,
    val code: String = "",
    val keyReady: Boolean = false,
    val rebinding: Boolean = false,
    val busy: Boolean = false,
    val failure: RemoteFailure? = null,
    val problem: SecretProblem? = null,
)

internal sealed interface SecretsDeviceIntent {
    data object Refresh : SecretsDeviceIntent
    data class Code(val value: String) : SecretsDeviceIntent
    data object Bind : SecretsDeviceIntent
    data object Rebind : SecretsDeviceIntent
}

internal sealed interface SecretsDeviceEvent {
    data object Bound : SecretsDeviceEvent
    data class Problem(val problem: SecretProblem) : SecretsDeviceEvent
}

internal class SecretsDeviceViewModel(
    private val repository: SecretsRepository,
    val unlock: SecretsUnlockSession,
    private val signer: SecretsDeviceSigner,
    private val io: CoroutineDispatcher,
) : StateViewModel<SecretsDeviceUiState, SecretsDeviceIntent, SecretsDeviceEvent>(SecretsDeviceUiState()) {
    private var material: DeviceKeyMaterial? = null
    private var attestation: String? = null

    init {
        start()
    }

    override fun handle(intent: SecretsDeviceIntent) {
        when (intent) {
            SecretsDeviceIntent.Refresh -> start()
            is SecretsDeviceIntent.Code -> updateState {
                copy(code = intent.value.uppercase().filter { it.isLetterOrDigit() }, problem = null)
            }
            SecretsDeviceIntent.Bind -> bind()
            SecretsDeviceIntent.Rebind -> rebind()
        }
    }

    private fun start() {
        updateState { copy(loading = true, failure = null, problem = null) }
        launch {
            unlock.awaitUnlocked()
            when (val device = repository.device()) {
                is Outcome.Success -> deviceLoaded(device.value)
                is Outcome.Failure -> updateState { copy(loading = false, failure = device.failure) }
            }
        }
    }

    private suspend fun deviceLoaded(device: DeviceEnrollment) {
        updateState { copy(loading = false).with(device) }
        when {
            !signer.isSupported() -> keyFailed(DeviceSignatureFailure.UNSUPPORTED)
            !device.enrolled -> requestKey()
            device.publicKey != null -> withContext(io) { signer.reconcileEnrollmentKey(device.publicKey) }
        }
    }

    private fun SecretsDeviceUiState.with(device: DeviceEnrollment): SecretsDeviceUiState =
        copy(enrolled = device.enrolled, deviceId = device.deviceId, enrolledAt = device.enrolledAt)

    private fun rebind() {
        if (!currentState.enrolled || currentState.rebinding || currentState.busy) return
        material = null
        attestation = null
        updateState {
            copy(
                rebinding = true,
                keyReady = false,
                code = "",
                problem = null,
                failure = null,
            )
        }
        launch { requestKey() }
    }

    private suspend fun requestKey() {
        when (val challenge = repository.deviceChallenge()) {
            is Outcome.Success -> createKey(challenge.value.challenge)
            is Outcome.Failure -> challengeFailed(secretProblem(challenge.failure))
        }
    }

    private suspend fun createKey(challenge: String) {
        attestation = challenge
        when (val result = withContext(io) { signer.createEnrollmentKey(challenge) }) {
            is DeviceKeyResult.Ready -> keyReady(result.material)
            is DeviceKeyResult.Failed -> keyFailed(result.reason)
        }
    }

    private fun challengeFailed(problem: SecretProblem) {
        updateState { copy(problem = problem, rebinding = false) }
        emit(SecretsDeviceEvent.Problem(problem))
    }

    private fun bind() {
        val state = currentState
        if (state.busy || state.code.isBlank()) return
        if (state.enrolled && !state.rebinding) return
        val material = material
        val attestation = attestation
        if (material == null || attestation == null) {
            updateState { copy(problem = SecretProblem.DeviceUnavailable) }
            return
        }
        updateState { copy(busy = true, problem = null, failure = null) }
        launch {
            when (
                val result = repository.enroll(state.code, material.publicKey, attestation, material.attestationChain)
            ) {
                is Outcome.Success -> bound(result.value)
                is Outcome.Failure -> updateState {
                    copy(busy = false, problem = secretProblem(result.failure))
                }
            }
        }
    }

    private suspend fun bound(device: DeviceEnrollment) {
        withContext(io) { signer.promoteEnrollmentKey() }
        updateState { copy(busy = false, code = "", rebinding = false).with(device) }
        emit(SecretsDeviceEvent.Bound)
    }

    private fun keyReady(material: DeviceKeyMaterial) {
        this.material = material
        updateState { copy(keyReady = true, problem = null) }
    }

    private fun keyFailed(reason: DeviceSignatureFailure) {
        val problem = signatureProblem(reason)
        updateState { copy(keyReady = false, problem = problem) }
        emit(SecretsDeviceEvent.Problem(problem))
    }
}

@ContributesIntoMap(AppScope::class, binding = binding<ViewModelSource>())
@ClassKey(SecretsDeviceViewModel::class)
@Inject
class SecretsDeviceViewModelSource internal constructor(
    private val scope: SecretsFeatureScope,
    private val unlock: SecretsUnlockSession,
    private val signer: SecretsDeviceSigner,
    @IoDispatcher private val io: CoroutineDispatcher,
) : ViewModelSource {
    override fun create(): ViewModel = scope.viewModel { SecretsDeviceViewModel(it.repository, unlock, signer, io) }
}
