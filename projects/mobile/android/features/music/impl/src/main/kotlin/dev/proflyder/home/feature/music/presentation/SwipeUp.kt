package dev.proflyder.home.feature.music.presentation

import android.annotation.SuppressLint
import android.content.Context
import android.view.GestureDetector
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import kotlin.math.abs

internal class SwipeUp(context: Context, private val onSwipe: () -> Unit) : View.OnTouchListener {
    private val minVelocity = ViewConfiguration.get(context).scaledMinimumFlingVelocity
    private val detector = GestureDetector(context, Fling())

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouch(view: View, event: MotionEvent): Boolean = detector.onTouchEvent(event) && event.actionMasked == MotionEvent.ACTION_UP

    private inner class Fling : GestureDetector.SimpleOnGestureListener() {
        override fun onFling(start: MotionEvent?, end: MotionEvent, velocityX: Float, velocityY: Float): Boolean {
            val upward = -velocityY > minVelocity && abs(velocityY) > abs(velocityX)
            if (upward) onSwipe()
            return upward
        }
    }
}
