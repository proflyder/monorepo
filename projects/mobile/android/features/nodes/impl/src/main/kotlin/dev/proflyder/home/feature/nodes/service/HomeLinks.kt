package dev.proflyder.home.feature.nodes.service

import android.content.Context
import android.content.Intent
import androidx.core.net.toUri
import dev.proflyder.home.core.runtime.IntentToken
import dev.proflyder.home.feature.push.PushIntents
import dev.zacsweers.metro.Inject

@Inject
internal class HomeLinks(private val context: Context, private val token: IntentToken) {
    fun to(route: String): Intent? = context.packageManager.getLaunchIntentForPackage(context.packageName)
        ?.setData("nodes:$route".toUri())
        ?.putExtra(PushIntents.EXTRA_DEEP_LINK, route)
        ?.putExtra(PushIntents.EXTRA_DEEP_LINK_TOKEN, token.current())
        ?.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
}
