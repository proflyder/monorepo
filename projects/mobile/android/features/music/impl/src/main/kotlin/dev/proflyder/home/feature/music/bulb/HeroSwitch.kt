package dev.proflyder.home.feature.music.bulb

import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner

internal class HeroSwitch(private val hero: BulbHero) : DefaultLifecycleObserver, BulbHero by hero {
    private var started = false
    private var wanted = false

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

    private fun apply() = hero.setActive(started && wanted)
}
