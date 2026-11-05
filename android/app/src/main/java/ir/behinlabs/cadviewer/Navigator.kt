package ir.behinlabs.cadviewer

import android.content.Context
import android.view.Choreographer
import android.view.GestureDetector
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.ViewConfiguration
import uniffi.dwg_android.ScreenView
import uniffi.dwg_android.Window

/**
 * The part of the drawing on screen, and the gestures that move it: drag to
 * pan, pinch or the mouse wheel to zoom about the fingers or the pointer,
 * twist two fingers to turn a plan ([rotatable]),
 * double-tap for [onDoubleTap]. [changed] is called after each move.
 */
class Navigator(context: Context, private val changed: () -> Unit) {
    /** Read by the GL thread, so replaced whole. */
    @Volatile
    var view = ScreenView(0.0, 0.0, 1.0, 0.0)
        private set
    var width = 0
    var height = 0
    var onDoubleTap: () -> Unit = {}

    /** A tap (not a drag, not the first half of a double): at its pixel. */
    var onTap: (Float, Float) -> Unit = { _, _ -> }

    /** Two fingers turning the view (a plan; a 3D view turns by one finger instead). */
    var rotatable = false

    /** When set, one finger turns a 3D view (by the pixels moved) instead of panning. */
    var onOrbit: ((Float, Float) -> Unit)? = null

    /** The last finger went up. */
    var onGestureEnd: () -> Unit = {}

    /** A one-finger drag moved the view. */
    var onPan: () -> Unit = {}

    /** Set while [lookAt] moves the view: [changed] need not record the view in the history. */
    var quiet = false
        private set

    /** Zoomed in this much from the next fit (for testing with adb). */
    var fitZoom = 1.0

    /** Turned this much (radians) after the next fit (for testing with adb). */
    var fitRotation = 0.0

    /** Shows all of `w`. */
    fun fit(w: Window) {
        if (width == 0 || height == 0) return
        val upp = (maxOf((w.maxX - w.minX) / width, (w.maxY - w.minY) / height) * FIT_MARGIN)
            .takeIf { it > 0 && it.isFinite() } ?: 1.0
        val fitted = ScreenView((w.minX + w.maxX) / 2, (w.minY + w.maxY) / 2, upp / fitZoom, fitRotation)
        fitZoom = 1.0
        fitRotation = 0.0
        stopIntro()
        if (introNext) {
            introNext = false
            startIntro(fitted)
        } else {
            view = fitted
            changed()
        }
    }

    /** The next [fit] eases in (as the desktop viewer does when a file opens). */
    var introNext = false

    private var introTarget: ScreenView? = null
    private val choreographer by lazy { Choreographer.getInstance() }

    /** From a little zoomed out to `target`, over [INTRO_MS], easing out. */
    private fun startIntro(target: ScreenView) {
        introTarget = target
        val t0 = System.nanoTime()
        val step = object : Choreographer.FrameCallback {
            override fun doFrame(frameTimeNanos: Long) {
                if (introTarget !== target) return
                val t = ((System.nanoTime() - t0) / 1e6 / INTRO_MS).coerceAtMost(1.0)
                if (t >= 1.0) {
                    stopIntro()
                    return
                }
                val e = 1.0 - Math.pow(1.0 - t, 3.0)
                view = ScreenView(target.centerX, target.centerY, target.unitsPerPixel / (INTRO_FROM + (1 - INTRO_FROM) * e), target.rotation)
                changed()
                choreographer.postFrameCallback(this)
            }
        }
        view = ScreenView(target.centerX, target.centerY, target.unitsPerPixel / INTRO_FROM, target.rotation)
        changed()
        choreographer.postFrameCallback(step)
    }

    /** Ends an intro early, at its target (a touch, or a new fit). */
    private fun stopIntro() {
        val target = introTarget ?: return
        introTarget = null
        view = target
        changed()
    }

    /** Zooms to `w` with a margin, keeping the view's turn. A point or a line still gets a sane scale. */
    fun zoomTo(w: Window) {
        if (width == 0 || height == 0) return
        introTarget = null
        val v = view
        val (sn, cs) = Math.sin(v.rotation) to Math.cos(v.rotation)
        // The size of `w` on screen: its corners, turned as the view is.
        val xs = listOf(w.minX, w.maxX)
        val ys = listOf(w.minY, w.maxY)
        val turned = xs.flatMap { x -> ys.map { y -> (cs * x - sn * y) to (sn * x + cs * y) } }
        val sw = turned.maxOf { it.first } - turned.minOf { it.first }
        val sh = turned.maxOf { it.second } - turned.minOf { it.second }
        val fitted = maxOf(sw / width, sh / height) * ZOOM_MARGIN
        // Not closer than a tenth of the view now when the shape is a point.
        val upp = fitted.takeIf { it > 0 && it.isFinite() } ?: (v.unitsPerPixel / 10)
        view = ScreenView((w.minX + w.maxX) / 2, (w.minY + w.maxY) / 2, upp, v.rotation)
        changed()
    }

    /** The point of the view under screen pixel (`x`, `y`) (y down). */
    fun toWorld(x: Float, y: Float): Pair<Double, Double> = view.fromPixel(x.toDouble(), y.toDouble(), width, height)

    /** Centres on (`x`, `y`) at the same scale, turned to `rotation` when given and [rotatable]; [quiet] meanwhile. */
    fun lookAt(x: Double, y: Double, rotation: Double?) {
        val v = view
        val t = if (rotatable && rotation != null && rotation.isFinite()) rotation else v.rotation
        if (!x.isFinite() || !y.isFinite()) return
        introTarget = null
        view = ScreenView(x, y, v.unitsPerPixel, t)
        quiet = true
        try {
            changed()
        } finally {
            quiet = false
        }
    }

    /** Shows `v` again (from the view history). */
    fun restore(v: ScreenView) {
        introTarget = null
        view = v
        changed()
    }

    /** The drawing's rectangle on screen. */
    fun window(): Window {
        val v = view
        val (hw, hh) = v.unitsPerPixel * width / 2 to v.unitsPerPixel * height / 2
        return Window(v.centerX - hw, v.centerY - hh, v.centerX + hw, v.centerY + hh)
    }

    /** The drawing's offset for a screen offset (pixels, y up), under the view's turn `t`. */
    private fun unturn(x: Double, y: Double, t: Double): Pair<Double, Double> {
        val (sn, cs) = Math.sin(t) to Math.cos(t)
        return (cs * x + sn * y) to (-sn * x + cs * y)
    }

    /** Moves the view by a scroll of (`dx`, `dy`) pixels, y down: `onScroll`'s distances (the content follows the finger). */
    private fun pan(dx: Float, dy: Float) {
        val v = view
        val (ox, oy) = unturn(dx.toDouble(), -dy.toDouble(), v.rotation)
        view = ScreenView(v.centerX + ox * v.unitsPerPixel, v.centerY + oy * v.unitsPerPixel, v.unitsPerPixel, v.rotation)
    }

    /**
     * Zooms by `f` and turns by `turn` radians (counter-clockwise), keeping
     * the drawing point at screen pixel (`x`, `y`) where it is.
     */
    private fun zoom(f: Double, x: Float, y: Float, turn: Double = 0.0) {
        val v = view
        val (fx, fy) = (x - width / 2.0) to (height / 2.0 - y)
        val (px, py) = unturn(fx * v.unitsPerPixel, fy * v.unitsPerPixel, v.rotation)
        val upp = v.unitsPerPixel / f
        val t = v.rotation + turn
        val (qx, qy) = unturn(fx * upp, fy * upp, t)
        view = ScreenView(v.centerX + px - qx, v.centerY + py - qy, upp, t)
        changed()
    }

    private var lastTwist: Double? = null

    /** What a two-finger gesture does, decided once the fingers have moved enough to tell: zooming or turning, never both. */
    private enum class Pinch { UNDECIDED, ZOOM, TURN }

    private var pinch = Pinch.UNDECIDED
    private var startSpan = 0.0
    private var turnArc = 0.0
    private val slop = ViewConfiguration.get(context).scaledTouchSlop

    private fun twist(event: MotionEvent) {
        if (event.pointerCount != 2) {
            lastTwist = null
            pinch = Pinch.UNDECIDED
            return
        }
        val (dx, dy) = (event.getX(1) - event.getX(0)).toDouble() to (event.getY(1) - event.getY(0)).toDouble()
        val angle = Math.atan2(dy, dx)
        val span = Math.hypot(dx, dy)
        val last = lastTwist
        lastTwist = angle
        if (last == null) {
            startSpan = span
            turnArc = 0.0
            pinch = if (rotatable) Pinch.UNDECIDED else Pinch.ZOOM
            return
        }
        if (event.actionMasked != MotionEvent.ACTION_MOVE) return
        var d = angle - last
        while (d > Math.PI) d -= 2 * Math.PI
        while (d < -Math.PI) d += 2 * Math.PI
        if (pinch == Pinch.UNDECIDED) {
            // Compare how far the fingers moved apart or together with how far they swung round (both in pixels).
            turnArc += d * span / 2
            val spread = Math.abs(span - startSpan) / 2
            if (Math.max(spread, Math.abs(turnArc)) < slop) return
            pinch = if (spread >= Math.abs(turnArc)) Pinch.ZOOM else Pinch.TURN
            if (pinch == Pinch.TURN) d = turnArc / (span / 2)
            else return
        }
        if (pinch != Pinch.TURN) return
        // The fingers' turn on the screen (y down) is clockwise for a positive angle.
        zoom(1.0, (event.getX(0) + event.getX(1)) / 2, (event.getY(0) + event.getY(1)) / 2, -d)
    }

    private var lastFocus = 0f to 0f

    private val scaler = ScaleGestureDetector(context, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
        override fun onScaleBegin(d: ScaleGestureDetector): Boolean {
            lastFocus = d.focusX to d.focusY
            return true
        }

        override fun onScale(d: ScaleGestureDetector): Boolean {
            // The fingers moving together pan.
            val (dx, dy) = d.focusX - lastFocus.first to d.focusY - lastFocus.second
            lastFocus = d.focusX to d.focusY
            pan(-dx, -dy)
            if (pinch == Pinch.ZOOM) zoom(d.scaleFactor.toDouble(), d.focusX, d.focusY)
            return true
        }
    })

    private val gestures = GestureDetector(context, object : GestureDetector.SimpleOnGestureListener() {
        override fun onSingleTapConfirmed(e: MotionEvent): Boolean {
            onTap(e.x, e.y)
            return true
        }

        override fun onScroll(e1: MotionEvent?, e2: MotionEvent, dx: Float, dy: Float): Boolean {
            val orbit = onOrbit
            if (orbit != null && e2.pointerCount == 1) {
                orbit(dx, dy)
                return true
            }
            pan(dx, dy)
            changed()
            onPan()
            return true
        }

        override fun onDoubleTap(e: MotionEvent): Boolean {
            onDoubleTap()
            return true
        }
    })

    fun onTouch(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) stopIntro()
        twist(event)
        scaler.onTouchEvent(event)
        if (!scaler.isInProgress) gestures.onTouchEvent(event)
        if (event.actionMasked == MotionEvent.ACTION_UP) onGestureEnd()
        return true
    }

    /** Mouse wheel (Waydroid, ChromeOS). */
    fun onGeneric(event: MotionEvent): Boolean {
        if (event.action != MotionEvent.ACTION_SCROLL) return false
        stopIntro()
        zoom(Math.pow(1.2, event.getAxisValue(MotionEvent.AXIS_VSCROLL).toDouble()), event.x, event.y)
        return true
    }
}

/** A zoom to a rectangle leaves this much more around it. */
private const val ZOOM_MARGIN = 1.15

/** The opening animation: how long, and the share of the final scale it starts from (0.92: a little zoomed out). */
private const val INTRO_MS = 300.0
private const val INTRO_FROM = 0.92

/** A fit leaves this much more than the drawing's extents, so its edges do not touch the screen's. */
private const val FIT_MARGIN = 1.04
