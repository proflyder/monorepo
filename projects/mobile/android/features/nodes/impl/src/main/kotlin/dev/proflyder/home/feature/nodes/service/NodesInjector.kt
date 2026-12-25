package dev.proflyder.home.feature.nodes.service

import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesTo

@ContributesTo(AppScope::class)
interface NodesInjector {
    fun inject(service: NodeAccessService)
}
