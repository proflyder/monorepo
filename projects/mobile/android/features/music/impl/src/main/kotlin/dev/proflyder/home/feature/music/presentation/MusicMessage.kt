package dev.proflyder.home.feature.music.presentation

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import dev.proflyder.home.feature.music.impl.R

internal data class MusicMessage(
    @DrawableRes val icon: Int,
    @StringRes val title: Int,
    @StringRes val hint: Int?,
    val retry: Boolean,
)

internal fun musicMessageOf(mode: MusicMode): MusicMessage? = when (mode) {
    MusicMode.IDLE -> MusicMessage(R.drawable.music_ic_note, R.string.music_idle_title, R.string.music_idle_hint, retry = false)
    MusicMode.OFFLINE -> MusicMessage(R.drawable.music_ic_offline, R.string.music_offline_title, null, retry = true)
    MusicMode.STATION_UNAVAILABLE ->
        MusicMessage(R.drawable.music_ic_offline, R.string.music_unavailable_title, R.string.music_unavailable_hint, retry = true)
    MusicMode.NOT_CONFIGURED ->
        MusicMessage(R.drawable.music_ic_note, R.string.music_not_configured_title, R.string.music_not_configured_hint, retry = false)
    MusicMode.LOADING, MusicMode.PLAYING -> null
}
