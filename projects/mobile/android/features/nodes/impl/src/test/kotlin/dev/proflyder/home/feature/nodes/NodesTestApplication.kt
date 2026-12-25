package dev.proflyder.home.feature.nodes

import android.app.Application
import android.os.Bundle
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.CreationExtras
import dev.proflyder.home.core.runtime.AppGraphHolder
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.core.theme.NotificationAccent
import dev.proflyder.home.core.theme.R
import dev.proflyder.home.core.ui.ViewModelFactoryProvider
import dev.proflyder.home.feature.nodes.service.NodeAccessService
import dev.proflyder.home.feature.nodes.service.NodeNotifications
import dev.proflyder.home.feature.nodes.service.NodesInjector

class NodesTestApplication : Application(), ViewModelFactoryProvider, AppGraphHolder {
    internal lateinit var viewModel: ViewModel
    internal lateinit var harness: NodesHarness

    internal val notifications by lazy { NodeNotifications(this, IntentToken(this), accent) }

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
