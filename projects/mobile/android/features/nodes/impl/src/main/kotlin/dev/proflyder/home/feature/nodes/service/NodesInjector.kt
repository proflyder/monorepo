package dev.proflyder.home.feature.nodes.service

import dev.proflyder.home.feature.nodes.tap.AccessPromptDismissal
import dev.proflyder.home.feature.nodes.tap.NotificationTapActivity
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesTo

@ContributesTo(AppScope::class)
interface NodesInjector {
    fun inject(service: NodeAccessService)

    fun inject(service: EnrolmentService)

    fun inject(activity: NotificationTapActivity)

    fun inject(receiver: AccessPromptDismissal)
}
