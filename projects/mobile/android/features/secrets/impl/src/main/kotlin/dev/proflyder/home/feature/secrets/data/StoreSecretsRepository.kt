package dev.proflyder.home.feature.secrets.data

import dev.proflyder.home.core.data.EntityStore
import dev.proflyder.home.core.data.FeatureLifetime
import dev.proflyder.home.core.data.RefreshMode
import dev.proflyder.home.core.data.SyncSignals
import dev.proflyder.home.core.data.refreshWhenStale
import dev.proflyder.home.core.model.DeviceAttestationChallenge
import dev.proflyder.home.core.model.DeviceEnrollment
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.SecretEntry
import dev.proflyder.home.core.model.SecretMetadata
import dev.proflyder.home.core.model.SecretRollback
import dev.proflyder.home.core.model.SecretValue
import dev.proflyder.home.core.model.SecretVersionRef
import dev.proflyder.home.core.model.StepUpChallenge
import dev.proflyder.home.core.model.StepUpOperation
import dev.proflyder.home.core.network.SecretsApi
import dev.proflyder.home.feature.secrets.SecretsCatalogState
import dev.proflyder.home.feature.secrets.SecretsRepository
import dev.proflyder.home.feature.secrets.SecretsScope
import dev.proflyder.home.feature.secrets.stepUpRequiredFailure
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn

@SingleIn(SecretsScope::class)
@Inject
internal class StoreSecretsRepository(
    private val api: SecretsApi,
    private val session: StepUpSession,
    unlock: SecretsUnlockSession,
    lifetime: FeatureLifetime,
    signals: SyncSignals,
) : SecretsRepository {
    private val truncated = MutableStateFlow(false)
    private val store = EntityStore(lifetime.scope, SecretEntry::path, fetch = ::fetchCatalog)

    override val catalog: StateFlow<SecretsCatalogState> = combine(store.items, store.load, truncated) { entries, load, cut ->
        SecretsCatalogState(loading = load.refreshing, entries = entries, truncated = cut, failure = load.failure)
    }.stateIn(lifetime.scope, SharingStarted.Eagerly, SecretsCatalogState())

    override val stepUpActive: StateFlow<Boolean> = session.active

    init {
        store.refreshWhenStale(signals, lifetime.scope) { unlock.unlocked.value }
    }

    override fun refresh() = store.refresh(RefreshMode.HARD)

    private suspend fun fetchCatalog(): Outcome<List<SecretEntry>> = when (val result = api.catalog()) {
        is Outcome.Failure -> result
        is Outcome.Success -> Outcome.Success(result.value.entries).also { truncated.value = result.value.truncated }
    }

    override suspend fun metadata(path: String): Outcome<SecretMetadata> = api.metadata(path)

    override suspend fun device(): Outcome<DeviceEnrollment> = api.device()

    override suspend fun deviceChallenge(): Outcome<DeviceAttestationChallenge> = api.deviceChallenge()

    override suspend fun enroll(
        code: String,
        publicKey: String,
        attestationChallenge: String,
        attestationChain: List<String>,
    ): Outcome<DeviceEnrollment> =
        api.enroll(code, publicKey, attestationChallenge, attestationChain)

    override suspend fun challenge(operation: StepUpOperation): Outcome<StepUpChallenge> = api.challenge(operation)

    override suspend fun stepUp(challenge: String, signature: String): Outcome<Unit> =
        when (val result = api.stepUp(challenge, signature)) {
            is Outcome.Success -> {
                session.start(result.value.session, result.value.expiresInSeconds)
                Outcome.Success(Unit)
            }
            is Outcome.Failure -> result
        }

    override suspend fun reveal(path: String, key: String, version: Long): Outcome<SecretValue> {
        val active = session.current() ?: return Outcome.Failure(stepUpRequiredFailure())
        return api.reveal(path, key, version, active).also { result ->
            if (result.failureOrNull()?.requiresStepUp == true) session.clear()
        }
    }

    override suspend fun update(
        path: String,
        key: String,
        value: String,
        cas: Long,
        challenge: String,
        signature: String,
    ): Outcome<SecretVersionRef> = api.update(path, key, value, cas, challenge, signature)

    override suspend fun rollback(
        path: String,
        version: Long,
        cas: Long,
        challenge: String,
        signature: String,
    ): Outcome<SecretRollback> = api.rollback(path, version, cas, challenge, signature)

    override suspend fun delete(
        path: String,
        cas: Long,
        version: Long,
        challenge: String,
        signature: String,
    ): Outcome<Unit> = api.delete(path, cas, version, challenge, signature)
}

internal val RemoteFailure.requiresStepUp: Boolean
    get() = this is RemoteFailure.Server && reason == "step_up_required"
