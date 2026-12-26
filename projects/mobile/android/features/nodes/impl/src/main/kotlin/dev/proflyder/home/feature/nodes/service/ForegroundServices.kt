package dev.proflyder.home.feature.nodes.service

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import androidx.core.content.ContextCompat
import dev.proflyder.home.core.model.AppLogger
import dev.proflyder.home.core.model.warn

internal fun specialUseType(): Int = when {
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
    else -> 0
}

internal fun Context.startInForeground(service: Class<out Service>, logger: AppLogger) {
    runCatching { ContextCompat.startForegroundService(this, Intent(this, service)) }
        .onFailure { logger.warn("NodeServices", "${service.simpleName} did not start", it) }
}
