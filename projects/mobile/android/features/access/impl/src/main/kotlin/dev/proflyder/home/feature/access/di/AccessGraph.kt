package dev.proflyder.home.feature.access.di

import dev.proflyder.home.core.data.FeatureLifetime
import dev.proflyder.home.core.data.FeatureScope
import dev.proflyder.home.core.runtime.FeatureScopes
import dev.proflyder.home.feature.access.AccessRepository
import dev.proflyder.home.feature.access.AccessScope
import dev.proflyder.home.feature.access.data.StoreAccessRepository
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.BindingContainer
import dev.zacsweers.metro.Binds
import dev.zacsweers.metro.ContributesTo
import dev.zacsweers.metro.GraphExtension
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.Provides
import dev.zacsweers.metro.SingleIn

@GraphExtension(AccessScope::class)
interface AccessGraph {
    val repository: AccessRepository

    @ContributesTo(AppScope::class)
    @GraphExtension.Factory
    fun interface Factory {
        fun createAccessGraph(@Provides lifetime: FeatureLifetime): AccessGraph
    }
}

@ContributesTo(AccessScope::class)
@BindingContainer
abstract class AccessBindings {
    @Binds
    internal abstract fun repository(impl: StoreAccessRepository): AccessRepository
}

@SingleIn(AppScope::class)
@Inject
class AccessFeatureScope internal constructor(
    factory: AccessGraph.Factory,
    scopes: FeatureScopes,
) : FeatureScope<AccessGraph> by scopes.create(factory::createAccessGraph)
