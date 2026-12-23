package dev.proflyder.home.di

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.lifecycle.ViewModelProvider
import dev.proflyder.home.core.access.AppAccessSource
import dev.proflyder.home.MainActivity
import dev.proflyder.home.core.navigation.AppActivityContribution
import dev.proflyder.home.core.navigation.BottomSlotContribution
import dev.proflyder.home.core.navigation.OverlayContribution
import dev.proflyder.home.core.navigation.DeepLinkResolver
import dev.proflyder.home.core.navigation.DeepLinkSource
import dev.proflyder.home.core.navigation.FeatureEntry
import dev.proflyder.home.core.navigation.FeatureRegistry
import dev.proflyder.home.core.navigation.NotificationTargets
import dev.proflyder.home.core.navigation.ToolbarAction
import dev.proflyder.home.core.navigation.ToolbarContribution
import dev.proflyder.home.core.presentation.ScreenSections
import dev.proflyder.home.core.runtime.AppStartable
import dev.proflyder.home.core.runtime.IoDispatcher
import dev.proflyder.home.core.settings.HomeDataStore
import dev.proflyder.home.core.settings.KeystoreTokenCipher
import dev.proflyder.home.core.settings.SealedPreferences
import dev.proflyder.home.core.settings.TokenCipher
import dev.proflyder.home.core.theme.AppearanceController
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.BindingContainer
import dev.zacsweers.metro.ContributesTo
import dev.zacsweers.metro.DependencyGraph
import dev.zacsweers.metro.Multibinds
import dev.zacsweers.metro.Provides
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.plus

@DependencyGraph(
    scope = AppScope::class,
    bindingContainers = [AppBindings::class],
)
interface AppGraph {
    val appearance: AppearanceController
    val startables: Set<AppStartable>
    val sealedPreferences: Set<SealedPreferences>

    val viewModelFactory: ViewModelProvider.Factory

    val screenSections: ScreenSections

    fun inject(activity: MainActivity)

    @DependencyGraph.Factory
    fun interface Factory {
        fun create(@Provides context: Context): AppGraph
    }
}

@BindingContainer
object AppBindings {
    @Provides
    @SingleIn(AppScope::class)
    fun provideDataStore(
        context: Context,
        scope: CoroutineScope,
        @IoDispatcher io: CoroutineDispatcher,
    ): DataStore<Preferences> = HomeDataStore.create(context, scope + io)

    @Provides
    @SingleIn(AppScope::class)
    fun provideTokenCipher(): TokenCipher = KeystoreTokenCipher()

    @Provides
    @SingleIn(AppScope::class)
    fun provideFeatureRegistry(entries: Set<FeatureEntry>): FeatureRegistry =
        FeatureRegistry(entries)

    @Provides
    @SingleIn(AppScope::class)
    fun provideDeepLinkResolver(
        sources: Set<DeepLinkSource>,
        targets: NotificationTargets,
        access: AppAccessSource,
    ): DeepLinkResolver = DeepLinkResolver(sources, targets, access)

    @Provides
    @SingleIn(AppScope::class)
    fun provideNotificationTargets(features: FeatureRegistry): NotificationTargets = NotificationTargets(features)
}

@ContributesTo(AppScope::class)
@BindingContainer
interface ChromeMultibindings {
    @Multibinds(allowEmpty = true)
    fun toolbarContributions(): Set<ToolbarContribution>

    @Multibinds(allowEmpty = true)
    fun toolbarActions(): Set<ToolbarAction>

    @Multibinds(allowEmpty = true)
    fun deepLinkSources(): Set<DeepLinkSource>

    @Multibinds(allowEmpty = true)
    fun appActivityContributions(): Set<AppActivityContribution>

    @Multibinds(allowEmpty = true)
    fun bottomSlotContributions(): Set<BottomSlotContribution>

    @Multibinds(allowEmpty = true)
    fun overlayContributions(): Set<OverlayContribution>
}
