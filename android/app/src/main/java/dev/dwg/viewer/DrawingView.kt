package dev.dwg.viewer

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
    override var onMessage: (String?) -> Unit = {}

    override var onPicked: (ULong?, Window?) -> Unit = { _, _ -> }

    override var onSelectionWindow: (ULong, Window?) -> Unit = { _, _ -> }

    private val nav: Navigator = Navigator(context) {
        requestRender()
        history.touch()
    }.apply {
        onDoubleTap = ::fit
        onTap = { x, y -> pickAt(x, y) }
    }

    private var frame: Bitmap? = null
    private var frameWindow: Window? = null

    private val worker = Executors.newSingleThreadExecutor()
    private var busy = false
    private var again = false

    private val bitmapPaint = Paint(Paint.FILTER_BITMAP_FLAG)

    override val history: ViewHistory = ViewHistory(
        this,
        { ViewPoint(nav.view, 0.0, 90.0) },
        { nav.restore(it.view) },
        { onHistoryChanged() },
    )

    override var onHistoryChanged: () -> Unit = {}

    override fun show(d: Drawing, layout: UInt) {
        history.reset()
        drawing = d
        this.layout = layout
        frame = null
        frameWindow = null
        fit()
    }

    override fun fit() {
        val d = drawing ?: return
        if (width == 0 || height == 0) return
        val l = layout
        worker.execute {
            val w = runCatching { d.initialWindow(l) }
            post { w.onSuccess(nav::fit).onFailure { failed(it) } }
        }
    }

    /** The CPU path shows the selection by its box only. */
    override fun setSelected(handle: ULong?) {}

    override fun layersChanged() = requestRender()

    override fun zoomAfterFit(f: Double) {
        nav.fitZoom = f
    }

    /** The CPU path draws the plan view only. */
    override fun angle() = Angle(0.0, 90.0)

    override fun screen(): Screen? =
        if (width == 0 || height == 0) null else Screen(nav.view, width, height)

    override fun pickAt(x: Float, y: Float) {
        val d = drawing ?: return
        val (v, w, h) = Triple(nav.view, width, height)
        val l = layout
        worker.execute {
            val r = runCatching {
                val handle = d.pick(l, v, x.toDouble(), y.toDouble(), w.toDouble(), h.toDouble())
                handle to handle?.let { d.entityWindow(l, it) }
            }
            post { onPicked(r.getOrNull()?.first, r.getOrNull()?.second) }
        }
    }

    override fun selectionWindow(handle: ULong) {
        val d = drawing ?: return
        val l = layout
        worker.execute {
            val win = runCatching { d.entityWindow(l, handle) }
            post { onSelectionWindow(handle, win.getOrNull()) }
        }
    }

    private fun failed(e: Throwable) {
        Log.w(MainActivity.TAG, "drawing failed", e)
        onMessage(e.message)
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
        worker.execute {
            val f = runCatching { d.render(l, win, w.toUInt(), dk) }
            post {
                busy = false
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

    override fun onTouchEvent(event: MotionEvent) = nav.onTouch(event)

    override fun onGenericMotionEvent(event: MotionEvent) =
        nav.onGeneric(event) || super.onGenericMotionEvent(event)
}
