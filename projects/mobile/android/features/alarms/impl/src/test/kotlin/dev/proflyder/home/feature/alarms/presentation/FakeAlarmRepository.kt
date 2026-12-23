package dev.proflyder.home.feature.alarms.presentation

import dev.proflyder.home.core.testing.FakeSyncSignals
import dev.proflyder.home.core.data.FeatureLifetime
import dev.proflyder.home.core.model.ConnectCode
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.model.Schedule
import dev.proflyder.home.feature.alarms.AlarmDraft
import dev.proflyder.home.feature.alarms.data.AlarmRemote
import dev.proflyder.home.feature.alarms.data.StoreAlarmRepository
import dev.proflyder.home.feature.alarms.withAlarmDraft
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob

private const val DAY_SECONDS = 86_400L

internal class FakeAlarmRemote(var alarms: List<Schedule> = emptyList()) : AlarmRemote {
    var listCalls = 0
    val stops = mutableListOf<String>()
    val gets = mutableListOf<String>()
    var failure: RemoteFailure? = null
    val createKeys = mutableListOf<String>()
    var createdDueUnix = 0L
    var toggleGate: CompletableDeferred<Unit>? = null
    private var created = 0

    override suspend fun list(): Outcome<List<Schedule>> {
        listCalls++
        return failure?.let { Outcome.Failure(it) } ?: Outcome.Success(alarms)
    }

    override suspend fun get(id: String): Outcome<Schedule> {
        gets += id
        return alarms.firstOrNull { it.id == id }?.let { Outcome.Success(it) }
            ?: Outcome.Failure(RemoteFailure.Server(httpStatus = 404, code = ConnectCode.NOT_FOUND, message = ""))
    }

    override suspend fun create(draft: AlarmDraft, idempotencyKey: String): Outcome<Schedule> {
        createKeys += idempotencyKey
        failure?.let { return Outcome.Failure(it) }
        created++
        val alarm = alarms.first().withAlarmDraft(draft).copy(id = "new-$created", nextDueUnix = createdDueUnix)
        alarms = alarms + alarm
        return Outcome.Success(alarm)
    }

    override suspend fun update(existing: Schedule, draft: AlarmDraft): Outcome<Schedule> {
        val current = alarms.first { it.id == existing.id }
        if (existing.revision != current.revision) return Outcome.Failure(RemoteFailure.Server(409, ConnectCode.ABORTED, ""))
        return Outcome.Success(existing.withAlarmDraft(draft).copy(revision = existing.revision + 1))
    }

    override suspend fun setEnabled(id: String, enabled: Boolean): Outcome<Schedule> {
        toggleGate?.await()
        return failure?.let { Outcome.Failure(it) } ?: Outcome.Success(alarms.first { it.id == id }.copy(enabled = enabled))
    }

    override suspend fun skipNextOccurrence(id: String): Outcome<Schedule> {
        alarms = alarms.map { if (it.id == id) it.copy(nextDueUnix = it.nextDueUnix + DAY_SECONDS) else it }
        return get(id)
    }

    override suspend fun delete(id: String): Outcome<Boolean> {
        failure?.let { return Outcome.Failure(it) }
        alarms = alarms.filterNot { it.id == id }
        return Outcome.Success(true)
    }

    override suspend fun snooze(id: String, minutes: Int): Outcome<Schedule> = get(id)

    override suspend fun stop(id: String): Outcome<Schedule> = get(id).also { stops += id }
}

internal fun testLifetime(): FeatureLifetime = FeatureLifetime(CoroutineScope(Dispatchers.Unconfined + SupervisorJob()))

internal fun FakeAlarmRemote.repository(signals: FakeSyncSignals = FakeSyncSignals()): StoreAlarmRepository =
    StoreAlarmRepository(this, testLifetime(), signals)
