package dev.proflyder.home.core.navigation

import android.view.ViewGroup
import androidx.appcompat.app.AppCompatActivity

interface OverlayContribution {
    val order: Int

    fun attach(activity: AppCompatActivity, overlay: ViewGroup)
}
