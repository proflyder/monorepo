package dev.proflyder.home.core.navigation

import android.view.ViewGroup
import androidx.appcompat.app.AppCompatActivity

interface BottomSlotContribution {
    val order: Int

    fun attach(activity: AppCompatActivity, slot: ViewGroup, navigator: Navigator)
}
