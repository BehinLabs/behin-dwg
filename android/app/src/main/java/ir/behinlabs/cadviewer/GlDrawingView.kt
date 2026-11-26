package ir.behinlabs.cadviewer

import android.content.Context
import android.graphics.Bitmap
import android.opengl.GLES30
import android.opengl.GLSurfaceView
import android.util.Log
import android.view.MotionEvent
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.Executors
import javax.microedition.khronos.egl.EGLConfig
import javax.microedition.khronos.opengles.GL10
import uniffi.dwg_android.Bbox
import uniffi.dwg_android.Angle
import uniffi.dwg_android.Drawing
import uniffi.dwg_android.GlRenderer
import uniffi.dwg_android.GpuScene
import uniffi.dwg_android.ScreenView
import uniffi.dwg_android.OverlayImage
import uniffi.dwg_android.Point
import uniffi.dwg_android.Window

/**
 * Shows a drawing on the GPU (OpenGL ES 3.0). Its buffers are built once on a
 * worker thread; panning and zooming only draw a frame. [onFailed] is called
 * (on the main thread) when this device cannot draw that way.
 */
class GlDrawingView(context: Context, private val onFailed: () -> Unit) : GLSurfaceView(context), Viewer {
    override val view get() = this
    override var drawing: Drawing? = null
        private set
    override var layout = 0u
        private set
    override var dark = false
        set(v) {
            // Also the blank surface before the first scene is drawn.
            renderer.setDark(v)
            field = v
            prepare()
        }
    override var onMessage: (Notice?) -> Unit = {}

    /** The drawing has depth, and the extents of its 3D part: a section
     *  plane can cut it. Set as each scene is built. */
    var onSceneInfo: ((Boolean, Bbox?) -> Unit) = { _, _ -> }

    override var onPicked: (ULong?, Window?) -> Unit = { _, _ -> }

    override var onSelectionWindow: (ULong, Window?) -> Unit = { _, _ -> }

    private val renderer = GlRenderer()
    private val nav: Navigator = Navigator(context) {
        requestRender()
        scheduleOverlay()
        if (!quietNav) history.touch()
    }.apply { onDoubleTap = ::fit }
    private val orbit: (Float, Float) -> Unit = { dx, dy ->
        // `dx`, `dy` are how far the finger moved back: the model follows it.
        azimuth += dx * ORBIT_DEG_PER_PX
        elevation = (elevation - dy * ORBIT_DEG_PER_PX).coerceIn(-89.0, 89.0)
        requestRender()
        history.touch()
        refreshSelectionWindow()
    }
    private val worker = Executors.newSingleThreadExecutor()
    private val density = resources.displayMetrics.density
    private var fitWhenSized = false

    // The viewing direction (degrees, see Affine::view), read by the GL thread.
    @Volatile
    private var azimuth = 0.0

    @Volatile
    private var elevation = 90.0

    // What the last build showed, and what is still to do about it.
    private var fitWindow: Window? = null
    private var fitWhenBuilt = false
    private var isoTried = false
    private var solid = false
    private var generation = 0

    // The text and the like are drawn by the CPU for the view the finger
    // left, a moment after it stopped.
    // Their memory is native (an overlay is megabytes, a scene far more) and
    // the garbage collector does not see it: each is closed once replaced.
    private var scene: GpuScene? = null

    override var sceneRevision = 0L
        private set
    private var overlay: OverlayImage? = null
    private var overlayPending = false
    private var overlayBusy = false
    private var overlayDirty = false
    private val overlayTask = Runnable { renderOverlay() }

    // The surface's size, for the GL thread.
    @Volatile
    private var surfaceSize = 0 to 0

    /** A list preview to read back from the screen, of [drawing]: [done] gets it (or null) on the main thread. */
    private class PreviewRequest(val drawing: Drawing, val size: Int, val done: (Bitmap?) -> Unit)

    // Waiting (main thread) for the drawing to be on screen with its text.
    private var previewWanted: PreviewRequest? = null

    // Handed to the GL thread: read the next frame.
    @Volatile
    private var previewToRead: PreviewRequest? = null

    init {
        setEGLContextClientVersion(3)
        // A depth buffer for the surfaces of 3D solids.
        setEGLConfigChooser(8, 8, 8, 8, 24, 0)
        // The flat shapes are built for one angle: again once it stops changing.
        nav.onGestureEnd = { if (solid) prepare() }
        nav.onPan = { onUserPan() }
        nav.onTap = { x, y ->
            val override = onPointTap
            when {
                override != null -> override(x, y)
                measuring -> measureAt(x, y)
                else -> pickAt(x, y)
            }
        }
        preserveEGLContextOnPause = true
        setRenderer(object : Renderer {
            override fun onSurfaceCreated(gl: GL10?, config: EGLConfig?) {
                if (!renderer.surfaceCreated()) {
                    post(onFailed)
                } else if (renderer.needsScene()) {
                    post(::prepare)
                }
            }

            override fun onSurfaceChanged(gl: GL10?, width: Int, height: Int) {
                surfaceSize = width to height
            }

            override fun onDrawFrame(gl: GL10?) {
                val (w, h) = surfaceSize
                try {
                    renderer.draw(w.toUInt(), h.toUInt(), nav.view, density, azimuth, elevation)
                } catch (e: Exception) {
                    Log.w(MainActivity.TAG, "drawing failed", e)
                }
                previewToRead?.let { req ->
                    previewToRead = null
                    val pixels = runCatching { readSquare(w, h) }
                        .onFailure { Log.w(MainActivity.TAG, "preview not read", it) }
                        .getOrNull()
                    worker.execute { finishPreview(req, pixels) }
                }
            }
        })
        renderMode = RENDERMODE_WHEN_DIRTY
    }

    override val history: ViewHistory = ViewHistory(
        this,
        { ViewPoint(nav.view, azimuth, elevation) },
        ::restoreView,
        { onHistoryChanged() },
    )

    override var onHistoryChanged: () -> Unit = {}

    /** Shows a view from the history; a turned solid has its flat shapes built again. */
    private fun restoreView(p: ViewPoint) {
        val turned = p.azimuth != azimuth || p.elevation != elevation
        azimuth = p.azimuth
        elevation = p.elevation
        nav.restore(p.view)
        if (solid && turned) prepare()
        refreshSelectionWindow()
    }

    /**
     * Reads the drawing back from the screen, [size] pixels square, once the
     * scene and its text are drawn for the view it settles on, and gives it to
     * [done] on the main thread (null if it could not be read, or another
     * drawing was shown first). It uses what the GPU already drew: drawing a
     * big drawing again on the CPU for its preview would need a second copy of
     * all its shapes, often more memory than the phone has.
     */
    fun capturePreview(size: Int, done: (Bitmap?) -> Unit) {
        val d = drawing ?: return done(null)
        previewWanted?.done?.invoke(null)
        previewWanted = PreviewRequest(d, size, done)
    }

    /** The overlay of the settled view is on screen: read the next frame if a preview is wanted. */
    private fun previewReady() {
        val req = previewWanted ?: return
        previewWanted = null
        if (req.drawing !== drawing) return req.done(null)
        previewToRead = req
        requestRender()
    }

    /** On the GL thread, after a frame is drawn: the square about its centre, RGBA rows top first. */
    private fun readSquare(width: Int, height: Int): Pair<Int, ByteArray>? {
        val (x, y, side) = previewSquare(width, height) ?: return null
        val buffer = ByteBuffer.allocateDirect(side * side * 4).order(ByteOrder.nativeOrder())
        val bound = IntArray(1)
        GLES30.glGetIntegerv(GLES30.GL_READ_FRAMEBUFFER_BINDING, bound, 0)
        GLES30.glBindFramebuffer(GLES30.GL_READ_FRAMEBUFFER, 0)
        GLES30.glReadPixels(x, y, side, side, GLES30.GL_RGBA, GLES30.GL_UNSIGNED_BYTE, buffer)
        val error = GLES30.glGetError()
        GLES30.glBindFramebuffer(GLES30.GL_READ_FRAMEBUFFER, bound[0])
        check(error == GLES30.GL_NO_ERROR) { "glReadPixels: error 0x${Integer.toHexString(error)}" }
        val bytes = ByteArray(buffer.capacity())
        buffer.get(bytes)
        return side to flipRows(bytes, side * 4)
    }

    /** Off the GL and main threads: [pixels] made a bitmap of the request's size, handed over. */
    private fun finishPreview(req: PreviewRequest, pixels: Pair<Int, ByteArray>?) {
        val bitmap = pixels?.let { (side, bytes) ->
            runCatching {
                val full = Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888)
                full.copyPixelsFromBuffer(ByteBuffer.wrap(bytes))
                if (side == req.size) {
                    full
                } else {
                    Bitmap.createScaledBitmap(full, req.size, req.size, true).also { full.recycle() }
                }
            }.onFailure { Log.w(MainActivity.TAG, "preview not made", it) }.getOrNull()
        }
        post { req.done(bitmap) }
    }

    override fun show(d: Drawing, layout: UInt) {
        previewWanted?.let { if (it.drawing !== d) { previewWanted = null; it.done(null) } }
        history.reset()
        drawing = d
        this.layout = layout
        isoTried = false
        resetAngle()
        fitWhenBuilt = true
        nav.introNext = true
        prepare()
    }

    override fun clear() {
        previewWanted?.let { previewWanted = null; it.done(null) }
        previewToRead = null
        // A scene or overlay still being made is closed when it comes back.
        generation++
        removeCallbacks(overlayTask)
        overlayPending = false
        overlayDirty = false
        history.reset()
        drawing = null
        selectedHandle = null
        fitWindow = null
        fitWhenBuilt = false
        restoreWhenBuilt = null
        keepViewWhenBuilt = false
        solid = false
        nav.onOrbit = null
        nav.rotatable = false
        val (old, oldOverlay) = scene to overlay
        scene = null
        overlay = null
        sceneRevision++
        // The renderer's own references go here; its GPU buffers with the next frame.
        renderer.clear()
        old?.close()
        oldOverlay?.close()
        requestRender()
        Log.i(MainActivity.TAG, "GPU view cleared")
    }

    private var restoreWhenBuilt: ViewPoint? = null

    /** The next scene is of the same view with other entities shown: its centre may have moved. */
    private var keepViewWhenBuilt = false

    override fun refresh(fit: Boolean, restore: ViewPoint?) {
        fitWhenBuilt = fit
        restoreWhenBuilt = restore
        keepViewWhenBuilt = true
        // Not the opening angle: the view stays as it is turned.
        isoTried = true
        prepare()
    }

    private fun resetAngle() {
        val a = drawing?.initialAngle(layout) ?: return
        azimuth = a.azimuth
        elevation = a.elevation
    }

    /** Builds the GPU buffers of the drawing's layout, in the current colours. */
    private fun prepare() {
        val d = drawing ?: return
        val (l, dk) = layout to dark
        val (az, el) = azimuth to elevation
        val gen = ++generation
        onMessage(Notice(context.getString(R.string.preparing), busy = true))
        worker.execute {
            val s = runCatching { d.gpuScene(l, dk, az, el) }
            post {
                if (gen != generation) {
                    s.onSuccess { it.close() }
                    return@post
                }
                s.onSuccess(::built).onFailure { failed(it) }
            }
        }
    }

    private fun built(s: GpuScene) {
        // A solid model turns by one finger; a plan (even with a few tall
        // lines) pans by one and turns by two.
        solid = s.hasSurfaces()
        nav.onOrbit = if (solid) orbit else null
        nav.rotatable = !solid
        // A 3D drawing that opens as a plan is turned to see its depth.
        if (fitWhenBuilt && solid && !isoTried && elevation > 89.0) {
            isoTried = true
            azimuth = ISO_AZIMUTH
            elevation = ISO_ELEVATION
            s.close()
            prepare()
            return
        }
        fitWindow = s.fitWindow()
        val old = scene
        val oldOverlay = overlay
        val keepViewWhenBuilt = this.keepViewWhenBuilt
        this.keepViewWhenBuilt = false
        // The view is relative to the scene's centre: a kept view is moved to
        // where the same part of the drawing is in the new one.
        if (keepViewWhenBuilt && !fitWhenBuilt && restoreWhenBuilt == null && old != null) {
            val (a, b) = old.offset() to s.offset()
            val (dx, dy) = (a.x - b.x) to (a.y - b.y)
            if (dx != 0.0 || dy != 0.0) {
                nav.restore(nav.view.let { ScreenView(it.centerX + dx, it.centerY + dy, it.unitsPerPixel, it.rotation) })
                history.shift(dx, dy)
            }
        }
        scene = s
        sceneRevision++
        overlay = null
        renderer.show(s)
        // After `scene` is the new one: the selection's box is measured in it.
        onSceneInfo(s.is3d(), s.bbox())
        old?.close()
        oldOverlay?.close()
        scheduleOverlay()
        onMessage(null)
        val back = restoreWhenBuilt
        restoreWhenBuilt = null
        if (back != null) {
            nav.restore(back.view)
            history.resume(back)
            requestRender()
        } else if (fitWhenBuilt) {
            fitWhenBuilt = false
            applyFit()
        } else {
            requestRender()
        }
    }

    override fun zoomTo(window: Window) = nav.zoomTo(window)

    override fun fit() {
        if (solid) {
            // Back to the opening angle.
            resetAngle()
            if (solid && elevation > 89.0) {
                azimuth = ISO_AZIMUTH
                elevation = ISO_ELEVATION
            }
            fitWhenBuilt = true
            prepare()
        } else {
            applyFit()
        }
    }

    private fun applyFit() {
        if (drawing == null) return
        if (width == 0 || height == 0) {
            fitWhenSized = true
            return
        }
        // Relative to the model's centre in the view.
        fitWindow?.let(nav::fit)
    }

    /** The box of the selection is placed again for each step of a turn, at most one at a time. */
    private var selectedHandle: ULong? = null
    private var boxBusy = false
    private var boxDirty = false

    private fun refreshSelectionWindow() {
        val h = selectedHandle ?: return
        if (boxBusy) {
            boxDirty = true
            return
        }
        val s = scene ?: return
        val (az, el) = azimuth to elevation
        boxBusy = true
        worker.execute {
            val win = runCatching { s.entityWindow(h, az, el) }
            post {
                boxBusy = false
                if (selectedHandle == h) onSelectionWindow(h, win.getOrNull())
                if (boxDirty) {
                    boxDirty = false
                    refreshSelectionWindow()
                }
            }
        }
    }

    override fun setSelected(handle: ULong?) {
        selectedHandle = handle
        renderer.setSelected(handle)
        requestRender()
        // The pattern hatches and text are in the overlay.
        scheduleOverlay()
    }

    override fun setBasemap(map: uniffi.dwg_android.Basemap?) {
        renderer.setBasemap(map)
        requestRender()
    }

    override fun layersChanged() {
        sceneRevision++
        requestRender()
        scheduleOverlay()
    }

    /** Asks for an overlay of the view as it is a moment from now; at most one at a time. */
    private fun scheduleOverlay() {
        if (overlayBusy) {
            overlayDirty = true
        } else if (!overlayPending) {
            overlayPending = true
            postDelayed(overlayTask, OVERLAY_DELAY_MS)
        }
    }

    private fun renderOverlay() {
        overlayPending = false
        val s = scene ?: return
        val (w, h) = surfaceSize
        if (w == 0 || h == 0) return
        val view = nav.view
        val sel = selectedHandle
        overlayBusy = true
        worker.execute {
            val img = runCatching { s.renderOverlay(view, w.toUInt(), h.toUInt(), density, sel) }
            post {
                overlayBusy = false
                // Placed by the view it was drawn for, so a late one still shows.
                img.onSuccess {
                    if (s === scene) {
                        val old = overlay
                        overlay = it
                        renderer.setOverlay(it)
                        old?.close()
                        requestRender()
                        // Not while the view still moves (the opening animation): its overlay follows.
                        if (!overlayDirty) previewReady()
                    } else {
                        it.close()
                    }
                }.onFailure { failed(it) }
                if (overlayDirty) {
                    overlayDirty = false
                    scheduleOverlay()
                }
            }
        }
    }

    /** For testing with adb: the next fit turns a plan by `degrees`. */
    fun rotateAfterFit(degrees: Double) {
        nav.fitRotation = Math.toRadians(degrees)
    }

    override fun angle() = Angle(azimuth, elevation)

    override fun screen(): Screen? {
        val (w, h) = surfaceSize
        return if (w == 0 || h == 0) null else Screen(nav.view, w, h)
    }

    /** Whether [nav] is following the device ([lookAt]): such moves are not history. */
    private val quietNav get() = nav.quiet

    override var onPointTap: ((Float, Float) -> Unit)? = null

    override var onUserPan: () -> Unit = {}

    override fun viewPointOf(x: Double, y: Double): Pair<Double, Double>? {
        if (drawing == null) return null
        val offset = scene?.offsetAt(azimuth, elevation) ?: return null
        return viewXY(x, y, azimuth, elevation)?.let { (vx, vy) -> (vx - offset.x) to (vy - offset.y) }
    }

    override fun drawingPointOf(vx: Double, vy: Double): Pair<Double, Double>? {
        if (drawing == null) return null
        // The 3D part is drawn at the live angle's offset, also mid-turn.
        val offset = scene?.offsetAt(azimuth, elevation) ?: return null
        return drawingXY(vx + offset.x, vy + offset.y, azimuth, elevation)
    }

    override fun lookAt(x: Double, y: Double, rotation: Double?) = nav.lookAt(x, y, rotation)

    override fun coordinateAt(x: Float, y: Float): Pair<Double, Double>? =
        nav.toWorld(x, y).let { drawingPointOf(it.first, it.second) }

    override fun snapPoint(x: Float, y: Float, result: (IdPointSnap?) -> Unit) {
        val s = scene
        val screen = screen()
        if (s == null || screen == null) { result(null); return }
        val (az, el) = azimuth to elevation
        worker.execute {
            val snap = runCatching {
                val offset = s.offsetAt(az, el)
                s.snapWith(screen.view, x.toDouble(), y.toDouble(),
                    screen.width.toDouble(), screen.height.toDouble(), az, el, snapModes.toUInt(), null)
                    ?.let { v ->
                        screen.idPointSnap(v.x, v.y, az, el, offset.x, offset.y,
                            v.world?.let { Triple(it.x, it.y, it.z) }, v.kind)
                    }
            }.onFailure { Log.w(MainActivity.TAG, "snap failed", it) }.getOrNull()
            post { result(if (scene === s && azimuth == az && elevation == el) snap else null) }
        }
    }

    override var measuring = false

    override var onMeasurePoint: (Double, Double, SnapInfo?, Long) -> Unit = { _, _, _, _ -> }

    override var snapModes: Int = SnapMode.defaults

    override var measureFrom: Pair<Double, Double>? = null

    override fun measureAt(x: Float, y: Float) {
        val (w, h) = surfaceSize
        val raw = nav.toWorld(x, y)
        // The tap is marked at once; the snap, found off the UI thread, moves it.
        // Dropped from the point before this tap (reporting the tap moves it on).
        val from = measureFrom?.let { Point(it.first, it.second) }
        val tap = nextTap()
        onMeasurePoint(raw.first, raw.second, null, tap)
        val s = scene
        if (s == null || w == 0 || h == 0) return
        val (v, az, el) = Triple(nav.view, azimuth, elevation)
        val modes = snapModes.toUInt()
        worker.execute {
            val snap = runCatching { s.snapWith(v, x.toDouble(), y.toDouble(), w.toDouble(), h.toDouble(), az, el, modes, from) }
                .onFailure { Log.w(MainActivity.TAG, "measure snap failed", it) }
            post {
                snap.getOrNull()?.let { onMeasurePoint(it.x, it.y, SnapInfo(it.kind, it.world?.z), tap) }
            }
        }
    }

    override fun pickAt(x: Float, y: Float) {
        val s = scene ?: return
        val (w, h) = surfaceSize
        if (w == 0 || h == 0) return
        val (v, az, el) = Triple(nav.view, azimuth, elevation)
        worker.execute {
            val r = runCatching {
                val handle = s.pick(v, x.toDouble(), y.toDouble(), w.toDouble(), h.toDouble(), az, el)
                handle to handle?.let { s.entityWindow(it, az, el) }
            }
            post { onPicked(r.getOrNull()?.first, r.getOrNull()?.second) }
        }
    }

    override fun selectionWindow(handle: ULong) {
        val s = scene ?: return
        val (az, el) = azimuth to elevation
        worker.execute {
            val win = runCatching { s.entityWindow(handle, az, el) }
            post { onSelectionWindow(handle, win.getOrNull()) }
        }
    }

    /** Cuts the drawing at a plane: axis 0 X, 1 Y, 2 Z, [at] along it;
     *  [flip] keeps the other side. What lies beyond is cut away at once. */
    fun setSection(axis: Int, at: Double, flip: Boolean) {
        renderer.setSection(axis.toUInt(), at, flip)
        requestRender()
    }

    /** No section plane. */
    fun clearSection() {
        renderer.clearSection()
        requestRender()
    }

    override fun zoomAfterFit(f: Double) {
        nav.fitZoom = f
    }

    private fun failed(e: Throwable) {
        Log.w(MainActivity.TAG, "drawing failed", e)
        onMessage(e.message?.let { Notice(it, isError = true) })
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        nav.width = w
        nav.height = h
        if (fitWhenSized) {
            fitWhenSized = false
            applyFit()
        }
        requestRender()
    }

    override fun onTouchEvent(event: MotionEvent) = nav.onTouch(event)

    override fun onGenericMotionEvent(event: MotionEvent) =
        nav.onGeneric(event) || super.onGenericMotionEvent(event)

    private companion object {
        const val ORBIT_DEG_PER_PX = 0.4
        const val OVERLAY_DELAY_MS = 80L
        const val ISO_AZIMUTH = 45.0
        const val ISO_ELEVATION = 35.264
    }
}
