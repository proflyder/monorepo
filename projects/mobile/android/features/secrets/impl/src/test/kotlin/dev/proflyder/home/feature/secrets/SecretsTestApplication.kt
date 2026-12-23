package dev.proflyder.home.feature.secrets

import android.app.Application
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.CreationExtras
import dev.proflyder.home.core.navigation.AppChromeState
import dev.proflyder.home.core.navigation.Destination
import dev.proflyder.home.core.navigation.Navigator
import dev.proflyder.home.core.navigation.NavigatorHost
import dev.proflyder.home.core.ui.ViewModelFactoryProvider
import dev.proflyder.home.feature.secrets.presentation.SecretsCatalogViewModel
import kotlinx.coroutines.flow.MutableStateFlow

class SecretsTestApplication : Application(), ViewModelFactoryProvider {
    internal var viewModel: ViewModel? = null

    override val viewModelFactory: ViewModelProvider.Factory = object : ViewModelProvider.Factory {
        override fun <T : ViewModel> create(modelClass: Class<T>): T =
            requireNotNull(modelClass.cast(requireNotNull(viewModel)))

        override fun <T : ViewModel> create(modelClass: Class<T>, extras: CreationExtras): T = create(modelClass)
    }
}

class SecretsTestActivity : FragmentActivity(), NavigatorHost {
    override val navigator = BackCounter()
}

class BackCounter : Navigator {
    var backs = 0

    override val chrome = MutableStateFlow(AppChromeState("system", 0))

    override fun selectTab(featureId: String) = Unit

    override fun navigate(destination: Destination) = Unit

    override fun openRoute(route: String): Boolean = false

    override fun back(): Boolean {
        backs++
        return true
    }
}

internal val catalogViewModel: Class<SecretsCatalogViewModel> = SecretsCatalogViewModel::class.java
