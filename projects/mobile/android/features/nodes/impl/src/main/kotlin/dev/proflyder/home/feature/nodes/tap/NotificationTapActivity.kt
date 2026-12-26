package dev.proflyder.home.feature.nodes.tap

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import dev.proflyder.home.core.runtime.appGraph
import dev.proflyder.home.feature.nodes.service.NodesInjector
import dev.zacsweers.metro.Inject

class NotificationTapActivity : Activity() {
    @Inject
    internal lateinit var taps: NotificationTaps

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        appGraph<NodesInjector>().inject(this)
        taps.targets(intent).firstOrNull(::isStarted)
        finish()
    }

    private fun isStarted(target: Intent): Boolean = runCatching { startActivity(target) }.isSuccess
}
