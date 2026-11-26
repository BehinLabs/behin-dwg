package ir.behinlabs.cadviewer

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.util.Log
import android.view.MotionEvent
import android.view.View
import java.nio.ByteBuffer
import java.util.concurrent.Executors
import uniffi.dwg_android.Angle
import uniffi.dwg_android.Drawing
import uniffi.dwg_android.ScreenView
import uniffi.dwg_android.Point
import uniffi.dwg_android.Window

/**
 * Shows a drawing drawn on the CPU (for devices without OpenGL ES 3.0). A
 * frame is drawn by the Rust renderer on a worker thread; until the next one
 * arrives the last frame is stretched to where its window now is, so
 * gestures stay smooth.
 */
class DrawingView(context: Context) : View(context), Viewer {
    override val view get() = this
    override var drawing: Drawing? = null
        private set
    override var layout = 0u
        private set
    override var dark = false
        set(v) {
            field = v
            requestRender()
        }
    override var onMessage: (Notice?) -> Unit = {}

    override var onPicked: (ULong?, Window?) -> Unit = { _, _ -> }

    override var onSelectionWindow: (ULong, Window?) -> Unit = { _, _ -> }

    private val nav: Navigator = Navigator(context) {
        requestRender()
        if (!quietNav) history.touch()
    }.apply {
        onDoubleTap = ::fit
        onPan = { onUserPan() }
        onTap = { x, y ->
            val override = onPointTap
            when {
                override != null -> override(x, y)
                measuring -> measureAt(x, y)
                else -> pickAt(x, y)
            }
        }
    }

    private var frame: Bitmap? = null
    private var frameWindow: Window? = null

    // The angle the frame and the navigated view are in, and the one the
    // fingers ask for (a turn rebuilds the drawing, so it is applied one
    // at a time).
    private var shown = Angle(0.0, 90.0)
    private var target = shown
    private var turning = false

    /** The angle the drawing opens at, which Fit returns to. */
    private var home = shown

    /** The drawing was built for another angle (the selection's box is to be placed again). */
    var onRebuilt: () -> Unit = {}
    var onSceneInfo: (Boolean) -> Unit = {}

    private val worker = Executors.newSingleThreadExecutor()

    override var sceneRevision = 0L
        private set
    private var busy = false
    private var again = false

    private val bitmapPaint = Paint(Paint.FILTER_BITMAP_FLAG)

    override val history: ViewHistory = ViewHistory(
        this,
        { ViewPoint(nav.view, shown.azimuth, shown.elevation) },
        { restoreView(it) },
        { onHistoryChanged() },
    )

    override var onHistoryChanged: () -> Unit = {}

    override fun show(d: Drawing, layout: UInt) {
        history.reset()
        drawing = d
        this.layout = layout
        sceneRevision++
        frame = null
        frameWindow = null
        shown = Angle(0.0, 90.0)
        target = shown
        nav.onOrbit = null
        nav.introNext = true
        val l = layout
        val first = shown
        worker.execute {
            val r = runCatching {
                val a = d.initialAngle(l)
                val solid = d.is3d(l)
                // As the GPU view: a solid opens in an isometric view.
                val angle = if (solid && a.elevation > 89.0) Angle(ISO_AZIMUTH, ISO_ELEVATION) else a
                Triple(solid, angle, d.hasDepth(l))
            }
            post {
                if (drawing !== d || layout != l || shown != first) return@post
                r.onSuccess { (solid, angle, depth) ->
                    onSceneInfo(depth)
                    nav.onOrbit = if (solid) orbit else null
                    nav.rotatable = !solid
                    shown = angle
                    target = angle
                    home = angle
                }.onFailure { failed(it) }
                fit()
            }
        }
    }

    override fun clear() {
        history.reset()
        // Work for it still running sees `drawing !== d` and drops its result.
        drawing = null
        sceneRevision++
        frame?.recycle()
        frame = null
        frameWindow = null
        pendingView = null
        nav.onOrbit = null
        nav.rotatable = false
        invalidate()
        Log.i(MainActivity.TAG, "CPU view cleared")
    }

    private val orbit: (Float, Float) -> Unit = { dx, dy ->
        target = Angle(
            target.azimuth + dx * ORBIT_DEG_PER_PX,
            (target.elevation - dy * ORBIT_DEG_PER_PX).coerceIn(-89.0, 89.0),
        )
        turn()
    }

    /** A view from the history: its angle too. */
    private fun restoreView(p: ViewPoint) {
        target = Angle(p.azimuth, p.elevation)
        if (target == shown) {
            nav.restore(p.view)
            return
        }
        turn(p.view)
    }

    /**
     * Moves the navigated view to the angle asked for: the drawing is built
     * again for it, and what is on screen stays where it is (the picture
     * is moved by as much as the drawing's rectangle moved) until the next
     * frame. With `view`, that view is then shown (a step of the history).
     */
    private fun turn(view: ScreenView? = null) {
        val d = drawing ?: return
        if (turning) {
            pendingView = view ?: pendingView
            return
        }
        val (from, to, l) = Triple(shown, target, layout)
        if (from == to) {
            view?.let(nav::restore)
            return
        }
        turning = true
        worker.execute {
            val r = runCatching { d.boundsAt(l, from) to d.boundsAt(l, to) }
            post {
                turning = false
                if (drawing !== d || layout != l) return@post
                r.onSuccess { (a, b) ->
                    val (dx, dy) = (b.minX + b.maxX - a.minX - a.maxX) / 2 to (b.minY + b.maxY - a.minY - a.maxY) / 2
                    val v = nav.view
                    shown = to
                    frameWindow = frameWindow?.let { Window(it.minX + dx, it.minY + dy, it.maxX + dx, it.maxY + dy) }
                    val next = view ?: pendingView
                    nav.restore(next ?: ScreenView(v.centerX + dx, v.centerY + dy, v.unitsPerPixel, v.rotation))
                }.onFailure { failed(it) }
                pendingView = null
                onRebuilt()
                if (shown != target) turn()
            }
        }
    }

    private var pendingView: ScreenView? = null

    override fun zoomTo(window: Window) = nav.zoomTo(window)

    override fun fit() {
        val d = drawing ?: return
        if (width == 0 || height == 0) return
        // Back to the opening angle too, as the GPU view does.
        val (l, a) = layout to home
        worker.execute {
            val w = runCatching { if (a == Angle(0.0, 90.0)) d.initialWindow(l) else d.boundsAt(l, a) }
            post {
                if (drawing !== d || layout != l) return@post
                w.onSuccess {
                    if (shown != a) {
                        shown = a
                        target = a
                        frame = null
                        frameWindow = null
                    }
                    nav.fit(it)
                    onRebuilt()
                }.onFailure { failed(it) }
            }
        }
    }

    private var selected: ULong? = null

    override fun setSelected(handle: ULong?) {
        selected = handle
        requestRender()
    }

    override fun setBasemap(map: uniffi.dwg_android.Basemap?) {
        drawing?.setBasemap(map)
        requestRender()
    }

    override fun layersChanged() {
        sceneRevision++
        requestRender()
    }

    override fun refresh(fit: Boolean, restore: ViewPoint?) {
        when {
            restore != null -> {
                nav.restore(restore.view)
                history.resume(restore)
            }
            fit -> fit()
        }
        sceneRevision++
        requestRender()
    }

    override fun zoomAfterFit(f: Double) {
        nav.fitZoom = f
    }

    override fun angle() = shown

    override fun screen(): Screen? =
        if (width == 0 || height == 0) null else Screen(nav.view, width, height)

    /** Whether [nav] is following the device ([lookAt]): such moves are not history. */
    private val quietNav get() = nav.quiet

    override var onPointTap: ((Float, Float) -> Unit)? = null

    override var onUserPan: () -> Unit = {}

    override fun viewPointOf(x: Double, y: Double): Pair<Double, Double>? {
        if (drawing == null) return null
        return viewXY(x, y, shown.azimuth, shown.elevation)
    }

    override fun drawingPointOf(vx: Double, vy: Double): Pair<Double, Double>? {
        if (drawing == null) return null
        return drawingXY(vx, vy, shown.azimuth, shown.elevation)
    }

    override fun lookAt(x: Double, y: Double, rotation: Double?) = nav.lookAt(x, y, rotation)

    override fun coordinateAt(x: Float, y: Float): Pair<Double, Double>? =
        nav.toWorld(x, y).let { drawingPointOf(it.first, it.second) }

    override fun snapPoint(x: Float, y: Float, result: (IdPointSnap?) -> Unit) {
        val d = drawing
        val screen = screen()
        if (d == null || screen == null) { result(null); return }
        val (l, a) = layout to shown
        worker.execute {
            val snap = runCatching {
                d.snapWith(l, a, screen.view, x.toDouble(), y.toDouble(),
                    screen.width.toDouble(), screen.height.toDouble(), snapModes.toUInt(), null)
                    ?.let { v ->
                        screen.idPointSnap(v.x, v.y, a.azimuth, a.elevation,
                            world = v.world?.let { Triple(it.x, it.y, it.z) }, kind = v.kind)
                    }
            }.onFailure { Log.w(MainActivity.TAG, "snap failed", it) }.getOrNull()
            post { result(if (drawing === d && layout == l && shown == a) snap else null) }
        }
    }

    override var measuring = false

    override var onMeasurePoint: (Double, Double, SnapInfo?, Long) -> Unit = { _, _, _, _ -> }

    override var snapModes: Int = SnapMode.defaults

    override var measureFrom: Pair<Double, Double>? = null

    override fun measureAt(x: Float, y: Float) {
        val d = drawing ?: return
        val raw = nav.toWorld(x, y)
        // The tap is marked at once; the snap, found off the UI thread, moves it.
        // Dropped from the point before this tap (reporting the tap moves it on).
        val from = measureFrom?.let { Point(it.first, it.second) }
        val tap = nextTap()
        onMeasurePoint(raw.first, raw.second, null, tap)
        val (v, w, h) = Triple(nav.view, width, height)
        val (l, a) = layout to shown
        val modes = snapModes.toUInt()
        worker.execute {
            val snap = runCatching { d.snapWith(l, a, v, x.toDouble(), y.toDouble(), w.toDouble(), h.toDouble(), modes, from) }
                .onFailure { Log.w(MainActivity.TAG, "measure snap failed", it) }
            post {
                snap.getOrNull()?.let { onMeasurePoint(it.x, it.y, SnapInfo(it.kind, it.world?.z), tap) }
            }
        }
    }

    override fun pickAt(x: Float, y: Float) {
        val d = drawing ?: return
        val (v, w, h) = Triple(nav.view, width, height)
        val (l, a) = layout to shown
        worker.execute {
            val r = runCatching {
                val handle = d.pickAt(l, a, v, x.toDouble(), y.toDouble(), w.toDouble(), h.toDouble())
                handle to handle?.let { d.entityWindowAt(l, a, it) }
            }
            post { onPicked(r.getOrNull()?.first, r.getOrNull()?.second) }
        }
    }

    override fun selectionWindow(handle: ULong) {
        val d = drawing ?: return
        val (l, a) = layout to shown
        worker.execute {
            val win = runCatching { d.entityWindowAt(l, a, handle) }
            post { onSelectionWindow(handle, win.getOrNull()) }
        }
    }

    private fun failed(e: Throwable) {
        Log.w(MainActivity.TAG, "drawing failed", e)
        onMessage(e.message?.let { Notice(it, isError = true) })
    }

    /** Draws the current window; requests during a render are folded into one. */
    private fun requestRender() {
        invalidate()
        val d = drawing ?: return
        if (width == 0 || height == 0) return
        if (busy) {
            again = true
            return
        }
        busy = true
        val win = nav.window()
        val (w, l, dk) = Triple(width, layout, dark)
        val (a, sel) = shown to selected
        val shaded = d.isShaded()
        worker.execute {
            val f = runCatching { d.renderAt(l, a, win, w.toUInt(), dk, sel) }
            post {
                busy = false
                // A frame of an angle left since is in another space.
                if (drawing !== d || l != layout || a != shown || shaded != d.isShaded()) {
                    requestRender()
                    return@post
                }
                f.onSuccess {
                    val b = Bitmap.createBitmap(it.width.toInt(), it.height.toInt(), Bitmap.Config.ARGB_8888)
                    b.copyPixelsFromBuffer(ByteBuffer.wrap(it.rgba))
                    frame = b
                    frameWindow = win
                }.onFailure { failed(it) }
                if (again) {
                    again = false
                    requestRender()
                }
                invalidate()
            }
        }
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        nav.width = w
        nav.height = h
        if (drawing != null && frameWindow == null) fit() else requestRender()
    }

    override fun onDraw(canvas: Canvas) {
        canvas.drawColor(if (dark) 0xff14161a.toInt() else Color.WHITE)
        val b = frame ?: return
        val fw = frameWindow ?: return
        val v = nav.view
        val upp = v.unitsPerPixel
        val rect = RectF(
            (width / 2 + (fw.minX - v.centerX) / upp).toFloat(),
            (height / 2 - (fw.maxY - v.centerY) / upp).toFloat(),
            (width / 2 + (fw.maxX - v.centerX) / upp).toFloat(),
            (height / 2 - (fw.minY - v.centerY) / upp).toFloat(),
        )
        canvas.drawBitmap(b, null, rect, bitmapPaint)
    }

    private companion object {
        const val ORBIT_DEG_PER_PX = 0.4
        const val ISO_AZIMUTH = 45.0
        const val ISO_ELEVATION = 35.264
    }

    override fun onTouchEvent(event: MotionEvent) = nav.onTouch(event)

    override fun onGenericMotionEvent(event: MotionEvent) =
        nav.onGeneric(event) || super.onGenericMotionEvent(event)
}
