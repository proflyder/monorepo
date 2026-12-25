package dev.proflyder.home.feature.push

import android.Manifest
import android.app.Application
import android.app.NotificationManager
import android.content.ComponentName
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import dev.proflyder.home.core.config.ConnectionConfig
import dev.proflyder.home.core.config.ConnectionSettingsStore
import dev.proflyder.home.core.config.TokenStatus
import dev.proflyder.home.core.model.DeviceIdentity
import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.network.PushDevicesApi
import dev.proflyder.home.core.runtime.AppActivation
import dev.proflyder.home.core.runtime.AppForeground
import dev.proflyder.home.core.runtime.AppVersion
import dev.proflyder.home.core.runtime.ForegroundState
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.core.testing.FakeClock
import dev.proflyder.home.core.testing.FakeSyncSignals
import dev.proflyder.home.core.theme.NotificationAccent
import dev.proflyder.home.core.ui.AndroidNotificationPermission
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class FindPhoneControllerTest {
    private object NoAccent : NotificationAccent {
        override fun color(): Int = 0
    }

    private class ServiceContext(base: Context) : ContextWrapper(base) {
        var refuse = false
        var started = 0

        override fun startForegroundService(service: Intent): ComponentName? {
            check(!refuse) { "background start is not allowed" }
            started += 1
            return service.component
        }
    }

    private val application: Application = RuntimeEnvironment.getApplication()
    private val context = ServiceContext(application)
    private val scope = TestScope()
    private val clock = FakeClock(wallMillis = NOW)
    private val notifier = PushNotifier(
        application,
        NoAccent,
        AndroidNotificationPermission(application),
        IntentToken(application),
    )
    private val controller = FindPhoneController(context, notifier, scope.backgroundScope)

    private fun inbox(): PushInbox {
        shadowOf(application).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        return PushInbox(application, NoTokens, registrar(), notifier, controller, FakeSyncSignals(), clock, emptySet())
    }

    @Test
    fun aRefusedServiceStartLeavesAFullScreenNotification() {
        context.refuse = true
        inbox().received(PushMessage.Find("where"), sentAtMillis = NOW)

        assertTrue(controller.ringing.value.active)
        val shown = shadowOf(notifications()).getNotification(notifier.findNotificationId())
        assertNotNull(shown)
        assertNotNull(shown!!.fullScreenIntent)
    }

    @Test
    fun openingTheScreenRingsAfterARefusedStart() {
        context.refuse = true
        controller.start("where")
        context.refuse = false
        controller.screenShown()
        controller.screenShown()

        assertEquals(1, context.started)
        assertEquals("where", controller.ringing.value.reason)
    }

    @Test
    fun theFallbackNotificationGoesAwayWithTheRequest() {
        context.refuse = true
        inbox().received(PushMessage.Find("where"), sentAtMillis = NOW)
        scope.advanceTimeBy(FindPhoneTiming.AUTO_STOP_MILLIS + 1)

        assertFalse(controller.ringing.value.active)
        assertNull(shadowOf(notifications()).getNotification(notifier.findNotificationId()))
    }

    @Test
    fun anOldRequestDoesNotRingAndAFreshOneDoes() {
        val inbox = inbox()
        inbox.received(PushMessage.Find("old"), sentAtMillis = NOW - 3_600_000)
        assertEquals(0, context.started)
        inbox.received(PushMessage.Find("fresh"), sentAtMillis = NOW - 30_000)
        assertEquals(1, context.started)
    }

    @Test
    fun aRequestWithoutASendTimeOrFromAheadOfTheClockStillRings() {
        assertFalse(FindPhoneTiming.isExpired(sentAtMillis = 0, nowMillis = NOW))
        assertFalse(FindPhoneTiming.isExpired(sentAtMillis = NOW + 60_000, nowMillis = NOW))
    }

    private fun notifications(): NotificationManager = application.getSystemService(NotificationManager::class.java)

    private fun registrar() = HomePushRegistrar(
        store = NoStore,
        tokens = NoTokens,
        publisher = PushRegistrationPublisher(NoApi, NoIdentity),
        settings = NoSettings,
        version = NoVersion,
        clock = clock,
        activation = Active,
        foreground = Active,
        scope = scope.backgroundScope,
    )

    private object NoStore : PushRegistrationStore {
        override val registration = MutableStateFlow(PushRegistration())
        override suspend fun load() = Unit
        override suspend fun saved(record: PushRegistrationRecord) = Unit
    }

    private object NoTokens : PushTokenSource {
        override val token = MutableStateFlow<String?>(null)
        override suspend fun fetch(): String? = null
        override fun refreshed(token: String) = Unit
        override fun revoked(token: String) = Unit
    }

    private object NoApi : PushDevicesApi {
        override suspend fun register(deviceId: String, token: String, appVersion: String): Outcome<Unit> = Outcome.Success(Unit)
        override suspend fun unregister(token: String): Outcome<Unit> = Outcome.Success(Unit)
    }

    private object NoIdentity : DeviceIdentity {
        override suspend fun deviceId(): String = "device"
        override fun defaultName(): String = "Pixel"
    }

    private object NoSettings : ConnectionSettingsStore {
        override val config = MutableStateFlow(ConnectionConfig())
        override val tokenStatus = MutableStateFlow(TokenStatus.entries.first())
        override suspend fun updateToken(bearerToken: String?): Outcome<Unit> = Outcome.Success(Unit)
    }

    private object NoVersion : AppVersion {
        override val name: String = "1.0"
        override val debuggable: Boolean = false
    }

    private object Active : AppActivation, AppForeground {
        override val active = MutableStateFlow(true)
        override val state = MutableStateFlow(ForegroundState(foreground = true, sinceElapsedNanos = 0))
        override fun activate() = Unit
        override suspend fun awaitActive() = Unit
    }

    private companion object {
        const val NOW = 1_795_200_000_000L
    }
}
