package dev.dwg.viewer

import android.content.Context
import android.view.GestureDetector
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import uniffi.dwg_android.ScreenView
import uniffi.dwg_android.Window

/**
 * The part of the drawing on screen, and the gestures that move it: drag to
 * pan, pinch or the mouse wheel to zoom about the fingers or the pointer,
 * double-tap for [onDoubleTap]. [changed] is called after each move.
 */
class Navigator(context: Context, private val changed: () -> Unit) {
    /** Read by the GL thread, so replaced whole. */
    @Volatile
    var view = ScreenView(0.0, 0.0, 1.0)
        private set
    var width = 0
    var height = 0
    var onDoubleTap: () -> Unit = {}

    /** Zoomed in this much from the next fit (for testing with adb). */
    var fitZoom = 1.0

    /** Shows all of `w`. */
    fun fit(w: Window) {
        if (width == 0 || height == 0) return
        val upp = maxOf((w.maxX - w.minX) / width, (w.maxY - w.minY) / height)
            .takeIf { it > 0 && it.isFinite() } ?: 1.0
        view = ScreenView((w.minX + w.maxX) / 2, (w.minY + w.maxY) / 2, upp / fitZoom)
        fitZoom = 1.0
        changed()
    }

    /** The drawing's rectangle on screen. */
    fun window(): Window {
        val v = view
        val (hw, hh) = v.unitsPerPixel * width / 2 to v.unitsPerPixel * height / 2
        return Window(v.centerX - hw, v.centerY - hh, v.centerX + hw, v.centerY + hh)
    }

    /** Zooms by `f` keeping the drawing point at screen pixel (`x`, `y`) where it is. */
    private fun zoom(f: Double, x: Float, y: Float) {
        val v = view
        val (fx, fy) = x - width / 2.0 to y - height / 2.0
        val wx = v.centerX + fx * v.unitsPerPixel
        val wy = v.centerY - fy * v.unitsPerPixel
        val upp = v.unitsPerPixel / f
        view = ScreenView(wx - fx * upp, wy + fy * upp, upp)
        changed()
    }

    private val scaler = ScaleGestureDetector(context, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
        override fun onScale(d: ScaleGestureDetector): Boolean {
            zoom(d.scaleFactor.toDouble(), d.focusX, d.focusY)
            return true
        }
    })

    private val gestures = GestureDetector(context, object : GestureDetector.SimpleOnGestureListener() {
        override fun onScroll(e1: MotionEvent?, e2: MotionEvent, dx: Float, dy: Float): Boolean {
            val v = view
            view = ScreenView(v.centerX + dx * v.unitsPerPixel, v.centerY - dy * v.unitsPerPixel, v.unitsPerPixel)
            changed()
            return true
        }

        override fun onDoubleTap(e: MotionEvent): Boolean {
            onDoubleTap()
            return true
        }
    })

    fun onTouch(event: MotionEvent): Boolean {
        scaler.onTouchEvent(event)
        if (!scaler.isInProgress) gestures.onTouchEvent(event)
        return true
    }

    /** Mouse wheel (Waydroid, ChromeOS). */
    fun onGeneric(event: MotionEvent): Boolean {
        if (event.action != MotionEvent.ACTION_SCROLL) return false
        zoom(Math.pow(1.2, event.getAxisValue(MotionEvent.AXIS_VSCROLL).toDouble()), event.x, event.y)
        return true
    }
}
