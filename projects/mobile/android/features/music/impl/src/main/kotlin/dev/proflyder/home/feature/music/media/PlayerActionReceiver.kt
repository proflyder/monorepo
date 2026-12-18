package dev.proflyder.home.feature.music.media

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import dev.proflyder.home.core.runtime.appGraph
import dev.proflyder.home.feature.music.MusicPlayer
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesTo
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

@ContributesTo(AppScope::class)
interface MusicReceiverGraph {
    val musicPlayer: MusicPlayer
    val musicScope: CoroutineScope
}

internal class PlayerActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        val command = PlayerIntents.commandOf(intent) ?: return
        val graph = context.appGraph<MusicReceiverGraph>()
        val pending = goAsync()
        graph.musicScope.launch { graph.musicPlayer.send(command) }.invokeOnCompletion { pending.finish() }
    }
}
