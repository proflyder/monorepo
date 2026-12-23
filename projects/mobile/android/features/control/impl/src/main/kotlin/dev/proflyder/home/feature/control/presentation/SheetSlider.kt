package dev.proflyder.home.feature.control.presentation

import android.os.Handler
import android.os.Looper
import com.google.android.material.slider.Slider

internal class SheetTouch {
    var active = false
        private set

    fun bind(slider: Slider, onRelease: (Float) -> Unit) {
        slider.addOnSliderTouchListener(object : Slider.OnSliderTouchListener {
            override fun onStartTrackingTouch(slider: Slider) {
                active = true
            }

            override fun onStopTrackingTouch(slider: Slider) {
                active = false
                onRelease(slider.value)
            }
        })
    }
}

internal class DelayedSend(private val send: () -> Unit) {
    private val handler = Handler(Looper.getMainLooper())
    private val run = Runnable { flush() }

    var waiting = false
        private set

    fun schedule() {
        waiting = true
        handler.removeCallbacks(run)
        handler.postDelayed(run, DELAY_MILLIS)
    }

    fun flush() {
        handler.removeCallbacks(run)
        if (!waiting) return
        waiting = false
        send()
    }

    private companion object {
        const val DELAY_MILLIS = 300L
    }
}
