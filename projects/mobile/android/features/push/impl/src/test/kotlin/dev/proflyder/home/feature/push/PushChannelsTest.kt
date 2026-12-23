package dev.proflyder.home.feature.push

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import androidx.core.app.NotificationManagerCompat
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.core.theme.AppTheme
import dev.proflyder.home.core.theme.AppearanceController
import dev.proflyder.home.core.theme.ThemedNotificationAccent
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import dev.proflyder.home.core.ui.AndroidNotificationPermission
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class PushChannelsTest {
    @Test
    fun theFindChannelIsSilentAndBypassesDnd() {
        val context = RuntimeEnvironment.getApplication()
        PushChannels.ensure(context)

        val find = manager(context).getNotificationChannel(PushChannels.FIND)
        assertNotNull(find)
        assertEquals(NotificationManager.IMPORTANCE_HIGH, find!!.importance)
        assertTrue(find.canBypassDnd())
        assertNull(find.sound)
        assertFalse(find.shouldVibrate())
    }

    @Test
    fun theOldLoudChannelIsDeleted() {
        val context = RuntimeEnvironment.getApplication()
        val manager = manager(context)
        manager.createNotificationChannel(
            NotificationChannel(
                PushChannels.LEGACY_FIND,
                "legacy",
                NotificationManager.IMPORTANCE_HIGH,
            ),
        )

        PushChannels.ensure(context)

        assertNull(manager.getNotificationChannel(PushChannels.LEGACY_FIND))
        assertNotNull(manager.getNotificationChannel(PushChannels.FIND))
    }

    @Test
    fun theNotificationsChannelStaysOrdinary() {
        val context = RuntimeEnvironment.getApplication()
        PushChannels.ensure(context)

        val notifications = NotificationManagerCompat.from(context)
            .getNotificationChannel(PushChannels.NOTIFICATIONS)
        assertNotNull(notifications)
        assertEquals(NotificationManager.IMPORTANCE_DEFAULT, notifications!!.importance)
        assertFalse(notifications.canBypassDnd())
    }

    @Test
    fun secretsNotificationsHideTheirPathOnTheLockScreen() {
        val context = RuntimeEnvironment.getApplication()
        PushChannels.ensure(context)
        org.robolectric.Shadows.shadowOf(context as android.app.Application)
            .grantPermissions(android.Manifest.permission.POST_NOTIFICATIONS)
        val notifier = PushNotifier(
            context,
            ThemedNotificationAccent(context, appearance(context)),
            AndroidNotificationPermission(context),
            IntentToken(context),
        )

        notifier.notify(PushMessage.Notify("Секреты", "Показ секрета", null, "secrets"))

        val notification = org.robolectric.Shadows.shadowOf(manager(context)).getNotification(71)
        assertNotNull(notification)
        assertEquals(Notification.VISIBILITY_SECRET, notification!!.visibility)
    }

    @Test
    fun everyNotificationKeepsItsOwnEntryAndTarget() {
        val context = RuntimeEnvironment.getApplication()
        PushChannels.ensure(context)
        org.robolectric.Shadows.shadowOf(context as android.app.Application)
            .grantPermissions(android.Manifest.permission.POST_NOTIFICATIONS)
        val notifier = PushNotifier(
            context,
            ThemedNotificationAccent(context, appearance(context)),
            AndroidNotificationPermission(context),
            IntentToken(context),
        )

        notifier.notify(PushMessage.Notify("Alert", "Door", PushDeepLink("alarms"), null, "n-1"))
        notifier.notify(PushMessage.Notify("Reminder", "Tea", PushDeepLink("reminders"), null, "n-2"))
        notifier.notify(PushMessage.Notify("Reminder", "Tea", PushDeepLink("reminders"), null, "n-2"))

        val shown = manager(context).activeNotifications.associateBy { it.tag }
        assertEquals(setOf("n-1", "n-2"), shown.keys)
        val routes = shown.mapValues { (_, entry) ->
            org.robolectric.Shadows.shadowOf(entry.notification.contentIntent).savedIntent
                .getStringExtra(PushIntents.EXTRA_DEEP_LINK)
        }
        assertEquals(mapOf("n-1" to "alarms", "n-2" to "reminders"), routes)
    }

    @Test
    @Suppress("DEPRECATION")
    fun theRingNotificationIsSilentAndAlertsOnce() {
        val context = RuntimeEnvironment.getApplication()
        PushChannels.ensure(context)

        val notification = PushNotifier(
            context,
            ThemedNotificationAccent(context, appearance(context)),
            AndroidNotificationPermission(context),
            IntentToken(context),
        ).ring("Рикардо")

        assertEquals(PushChannels.FIND, notification.channelId)
        assertNull(notification.sound)
        assertNull(notification.vibrate)
        assertTrue(notification.flags and Notification.FLAG_ONLY_ALERT_ONCE != 0)
        assertNotNull(notification.fullScreenIntent)
        assertNull(notification.group)
        assertEquals(Notification.GROUP_ALERT_ALL, notification.groupAlertBehavior)
        assertEquals(AppTheme.EMERALD.palette.light.primary, notification.color)
    }

    private fun appearance(context: android.content.Context) = AppearanceController(
        PreferenceDataStoreFactory.create { File(context.filesDir, "push-appearance.preferences_pb") },
        CoroutineScope(Dispatchers.Unconfined),
        Dispatchers.Unconfined,
        Dispatchers.Unconfined,
    )

    private fun manager(context: android.content.Context): NotificationManager =
        context.getSystemService(NotificationManager::class.java)
}
