package dev.proflyder.home.feature.chat.presentation

import android.app.Application
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.CreationExtras
import dev.proflyder.home.core.ui.ViewModelFactoryProvider

class ChatTestApplication : Application(), ViewModelFactoryProvider {
    internal var viewModel: ViewModel? = null

    override val viewModelFactory: ViewModelProvider.Factory = object : ViewModelProvider.Factory {
        override fun <T : ViewModel> create(modelClass: Class<T>, extras: CreationExtras): T =
            requireNotNull(modelClass.cast(viewModel))
    }
}
