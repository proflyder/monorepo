package dev.proflyder.home.feature.secrets.di

import dev.proflyder.home.core.data.FeatureLifetime
import dev.proflyder.home.core.data.FeatureScope
import dev.proflyder.home.core.runtime.FeatureScopes
import dev.proflyder.home.feature.secrets.SecretsRepository
import dev.proflyder.home.feature.secrets.SecretsScope
import dev.proflyder.home.feature.secrets.data.StoreSecretsRepository
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.BindingContainer
import dev.zacsweers.metro.Binds
import dev.zacsweers.metro.ContributesTo
import dev.zacsweers.metro.GraphExtension
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.Provides
import dev.zacsweers.metro.SingleIn

@GraphExtension(SecretsScope::class)
interface SecretsGraph {
    val repository: SecretsRepository

    @ContributesTo(AppScope::class)
    @GraphExtension.Factory
    fun interface Factory {
        fun createSecretsGraph(@Provides lifetime: FeatureLifetime): SecretsGraph
    }
}

@ContributesTo(SecretsScope::class)
@BindingContainer
abstract class SecretsBindings {
    @Binds
    internal abstract fun repository(impl: StoreSecretsRepository): SecretsRepository
}

@SingleIn(AppScope::class)
@Inject
class SecretsFeatureScope internal constructor(
    factory: SecretsGraph.Factory,
    scopes: FeatureScopes,
) : FeatureScope<SecretsGraph> by scopes.create(factory::createSecretsGraph)
