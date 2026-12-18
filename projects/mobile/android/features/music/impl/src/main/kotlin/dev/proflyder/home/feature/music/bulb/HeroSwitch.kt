package dev.proflyder.home.feature.music.bulb

import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner

internal class HeroSwitch(
    private val hero: BulbHero,
    private val onShown: (Boolean) -> Unit = {},
) : DefaultLifecycleObserver, BulbHero by hero {
    private var started = false
    private var wanted = false
    private var shown = false

    fun setWanted(wanted: Boolean) {
        this.wanted = wanted
        apply()
    }

    override fun onStart(owner: LifecycleOwner) {
        started = true
        apply()
    }

    override fun onStop(owner: LifecycleOwner) {
        started = false
        apply()
    }

    override fun onDestroy(owner: LifecycleOwner) {
        started = false
        apply()
        hero.release()
    }

    private fun apply() {
        val next = started && wanted
        hero.setActive(next)
        if (next == shown) return
        shown = next
        onShown(next)
    }
}
