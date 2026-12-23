package dev.proflyder.home.feature.secrets

import dev.proflyder.home.core.data.FeatureLifetime
import dev.proflyder.home.core.data.SyncSignal
import dev.proflyder.home.core.data.SyncSignals
import dev.proflyder.home.core.model.DeviceAttestationChallenge
import dev.proflyder.home.core.model.DeviceEnrollment
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.SecretCatalog
import dev.proflyder.home.core.model.SecretMetadata
import dev.proflyder.home.core.model.SecretOperation
import dev.proflyder.home.core.model.SecretRollback
import dev.proflyder.home.core.model.SecretValue
import dev.proflyder.home.core.model.SecretVersionRef
import dev.proflyder.home.core.model.StepUpChallenge
import dev.proflyder.home.core.model.StepUpOperation
import dev.proflyder.home.core.model.StepUpSession
import dev.proflyder.home.core.network.SecretsApi
import dev.proflyder.home.feature.secrets.data.SecretsUnlockSession
import dev.proflyder.home.feature.secrets.data.StoreSecretsRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class StoreSecretsRepositoryTest {
    private class FakeApi : SecretsApi {
        var reveals = 0
        var catalogs = 0
        var lastChallenge: SecretOperation? = null

        override suspend fun catalog(): Outcome<SecretCatalog> {
            catalogs++
            return Outcome.Success(SecretCatalog(listOf(FakeSecretsRepository.entry("k8s/test")), true))
        }

        override suspend fun metadata(path: String): Outcome<SecretMetadata> =
            Outcome.Success(FakeSecretsRepository.metadata())

        override suspend fun device(): Outcome<DeviceEnrollment> =
            Outcome.Success(DeviceEnrollment(true, "device-1", 1))

        override suspend fun deviceChallenge(): Outcome<DeviceAttestationChallenge> =
            Outcome.Success(DeviceAttestationChallenge("attestation", 900))

        override suspend fun enroll(
            code: String,
            publicKey: String,
            attestationChallenge: String,
            attestationChain: List<String>,
        ): Outcome<DeviceEnrollment> = Outcome.Success(DeviceEnrollment(true, "device-1", 1))

        override suspend fun challenge(operation: StepUpOperation): Outcome<StepUpChallenge> {
            lastChallenge = operation.operation
            return Outcome.Success(StepUpChallenge("challenge-1", "payload-1", 60))
        }

        override suspend fun stepUp(challenge: String, signature: String): Outcome<StepUpSession> =
            Outcome.Success(StepUpSession("session-1", 300))

        override suspend fun reveal(
            path: String,
            key: String,
            version: Long,
            session: String,
        ): Outcome<SecretValue> {
            reveals++
            return Outcome.Success(SecretValue(path, version, key, "value"))
        }

        override suspend fun update(
            path: String,
            key: String,
            value: String,
            cas: Long,
            challenge: String,
            signature: String,
        ): Outcome<SecretVersionRef> = Outcome.Success(SecretVersionRef(path, cas + 1, key))

        override suspend fun rollback(
            path: String,
            version: Long,
            cas: Long,
            challenge: String,
            signature: String,
        ): Outcome<SecretRollback> = Outcome.Success(SecretRollback(path, version, cas + 1))

        override suspend fun delete(
            path: String,
            cas: Long,
            version: Long,
            challenge: String,
            signature: String,
        ): Outcome<Unit> = Outcome.Success(Unit)
    }

    private class FakeSignals : SyncSignals {
        override val signals = MutableSharedFlow<SyncSignal>(extraBufferCapacity = 1)
    }

    private val syncSignals = FakeSignals()
    private val unlock = SecretsUnlockSession()

    private fun repository(api: SecretsApi, scope: CoroutineScope) = StoreSecretsRepository(
        api,
        dev.proflyder.home.feature.secrets.data.StepUpSession(FakeClock(), scope),
        unlock,
        FeatureLifetime(scope),
        syncSignals,
    )

    @Test
    fun aStaleReturnReloadsTheCatalogOnlyWhenUnlocked() = runTest {
        val api = FakeApi()
        val repository = repository(api, backgroundScope)
        runCurrent()

        syncSignals.signals.emit(SyncSignal.Stale)
        runCurrent()
        assertEquals(0, api.catalogs)

        unlock.unlock()
        syncSignals.signals.emit(SyncSignal.Stale)
        runCurrent()

        assertEquals(1, api.catalogs)
        assertEquals(listOf("k8s/test"), repository.catalog.value.entries.map { it.path })
        assertTrue(repository.catalog.value.truncated)
    }

    @Test
    fun theRevealSessionExpiresAfterFiveMinutes() = runTest {
        val api = FakeApi()
        val repository = repository(api, TestScope(testScheduler))

        repository.stepUp("challenge-1", "signature-1")
        assertTrue(repository.stepUpActive.value)

        advanceTimeBy(300_001)
        runCurrent()

        assertFalse(repository.stepUpActive.value)
        val failure = repository.reveal(FakeSecretsRepository.PATH, "token", 3).failureOrNull()
        assertEquals("step_up_required", (failure as dev.proflyder.home.core.model.RemoteFailure.Server).reason)
        assertEquals(0, api.reveals)
    }

    @Test
    fun aSessionAllowsRepeatedRevealsWithinItsWindow() = runTest {
        val api = FakeApi()
        val repository = repository(api, TestScope(testScheduler))
        repository.stepUp("challenge-1", "signature-1")

        assertTrue(repository.reveal(FakeSecretsRepository.PATH, "token", 3) is Outcome.Success)
        assertTrue(repository.reveal(FakeSecretsRepository.PATH, "endpoint", 3) is Outcome.Success)
        assertEquals(2, api.reveals)
    }

    @Test
    fun theDeviceEndpointsAreExposedDirectly() = runTest {
        val api = FakeApi()
        val repository = repository(api, TestScope(testScheduler))

        assertTrue(repository.device() is Outcome.Success)
        assertTrue(repository.deviceChallenge() is Outcome.Success)
        assertTrue(repository.enroll("code", "key", "attestation", emptyList()) is Outcome.Success)
        assertTrue(repository.challenge(StepUpOperation.Session) is Outcome.Success)
        assertEquals(SecretOperation.SESSION, api.lastChallenge)
    }
}
