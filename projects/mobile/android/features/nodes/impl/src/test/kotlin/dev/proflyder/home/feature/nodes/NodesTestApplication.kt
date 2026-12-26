package dev.proflyder.home.feature.nodes

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.content.IntentFilter
import android.os.Bundle
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.CreationExtras
import dev.proflyder.home.core.runtime.AppGraphHolder
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.core.theme.NotificationAccent
import dev.proflyder.home.core.theme.R
import dev.proflyder.home.core.ui.NotificationPermission
import dev.proflyder.home.core.ui.ViewModelFactoryProvider
import dev.proflyder.home.feature.nodes.connector.StockAppDoor
import dev.proflyder.home.feature.nodes.service.EnrolmentService
import dev.proflyder.home.feature.nodes.service.HomeLinks
import dev.proflyder.home.feature.nodes.service.NodeAccessService
import dev.proflyder.home.feature.nodes.service.NodeNotifications
import dev.proflyder.home.feature.nodes.service.NodesInjector
import dev.proflyder.home.feature.nodes.tap.AccessPromptDismissal
import dev.proflyder.home.feature.nodes.tap.AccessPrompts
import dev.proflyder.home.feature.nodes.tap.NotificationTapActivity
import dev.proflyder.home.feature.nodes.tap.NotificationTaps
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.robolectric.Shadows.shadowOf

class NodesTestApplication : Application(), ViewModelFactoryProvider, AppGraphHolder {
    internal lateinit var viewModel: ViewModel
    internal lateinit var harness: NodesHarness

    internal val links by lazy { HomeLinks(this, IntentToken(this)) }
    internal val notifications by lazy { NodeNotifications(this, links, accent) }
    internal val promptScope = CoroutineScope(Dispatchers.Unconfined)
    internal var isAllowed = true
    internal val permission = object : NotificationPermission {
        override fun granted(): Boolean = isAllowed
    }
    internal val prompts by lazy {
        AccessPrompts(this, harness.sessions, harness.store, harness.apps, notifications, permission, harness.clock, promptScope)
    }
    internal val taps by lazy {
        NotificationTaps(StockAppDoor(harness.sessions, harness.apps, harness.hold), prompts, harness.requests, links)
    }

    override val viewModelFactory: ViewModelProvider.Factory = object : ViewModelProvider.Factory {
        override fun <T : ViewModel> create(modelClass: Class<T>): T = requireNotNull(modelClass.cast(viewModel))

        override fun <T : ViewModel> create(modelClass: Class<T>, extras: CreationExtras): T = create(modelClass)
    }

    override val appGraph: Any = object : NodesInjector {
        override fun inject(service: NodeAccessService) {
            service.sessions = harness.sessions
            service.board = harness.board
            service.notifications = notifications
            service.appScope = harness.scope
        }

        override fun inject(service: EnrolmentService) {
            service.run = harness.run
            service.notifications = notifications
        }

        override fun inject(activity: NotificationTapActivity) {
            activity.taps = taps
        }

        override fun inject(receiver: AccessPromptDismissal) {
            receiver.prompts = prompts
        }
    }

    internal fun addLauncher() {
        val launcher = ComponentName(this, NodesTestActivity::class.java)
        val filter = IntentFilter(Intent.ACTION_MAIN).apply { addCategory(Intent.CATEGORY_LAUNCHER) }
        shadowOf(packageManager).addActivityIfNotPresent(launcher)
        shadowOf(packageManager).addIntentFilterForActivity(launcher, filter)
    }

    private val accent = object : NotificationAccent {
        override fun color(): Int = 0
    }
}

class NodesTestActivity : FragmentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        theme.applyStyle(R.style.ThemeOverlay_Home_Neon, true)
        super.onCreate(savedInstanceState)
    }
}
