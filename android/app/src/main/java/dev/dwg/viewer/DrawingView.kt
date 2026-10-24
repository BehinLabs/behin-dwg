package dev.dwg.viewer

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.util.Log
import android.util.TypedValue
import android.view.GestureDetector
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.View
import java.nio.ByteBuffer
import java.util.concurrent.Executors
import uniffi.dwg_android.Drawing
import uniffi.dwg_android.Window

/**
 * Shows a drawing and pans and zooms it. A frame is drawn by the Rust renderer
 * on a worker thread; until the next one arrives the last frame is stretched
 * to where its window now is, so gestures stay smooth.
 */
class DrawingView(context: Context) : View(context) {
    var drawing: Drawing? = null
        private set
    var layout = 0u
        private set
    var dark = false
        set(v) {
            field = v
            requestRender()
        }

    /** Shown instead of the drawing (opening, an error). */
    var message: String? = "Open a drawing"
        set(v) {
            field = v
            invalidate()
        }

    // The view: the drawing point at the centre and drawing units per pixel.
    private var cx = 0.0
    private var cy = 0.0
    private var upp = 1.0

    private var frame: Bitmap? = null
    private var frameWindow: Window? = null

    private val worker = Executors.newSingleThreadExecutor()
    private var busy = false
    private var again = false

    private val bitmapPaint = Paint(Paint.FILTER_BITMAP_FLAG)
    private val textPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        textSize = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, 16f, resources.displayMetrics)
    }

    fun show(d: Drawing, layout: UInt = 0u) {
        drawing = d
        this.layout = layout
        frame = null
        frameWindow = null
        message = null
        fit()
    }

    /** Back to what the drawing opens at. */
    fun fit() {
        val d = drawing ?: return
        if (width == 0 || height == 0) return
        val l = layout
        worker.execute {
            val w = runCatching { d.initialWindow(l) }
            post {
                w.onSuccess {
                    cx = (it.minX + it.maxX) / 2
                    cy = (it.minY + it.maxY) / 2
                    upp = maxOf((it.maxX - it.minX) / width, (it.maxY - it.minY) / height)
                        .takeIf { u -> u > 0 && u.isFinite() } ?: 1.0
                    requestRender()
                }.onFailure { failed(it) }
            }
        }
    }

    private fun failed(e: Throwable) {
        Log.w(MainActivity.TAG, "drawing failed", e)
        message = e.message
    }

    private fun window() = Window(
        cx - upp * width / 2, cy - upp * height / 2,
        cx + upp * width / 2, cy + upp * height / 2,
    )

    /** Draws the current window; requests during a render are folded into one. */
    fun requestRender() {
        invalidate()
        val d = drawing ?: return
        if (width == 0 || height == 0) return
        if (busy) {
            again = true
            return
        }
        busy = true
        val win = window()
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
        if (drawing != null && frameWindow == null) fit() else requestRender()
    }

    override fun onDraw(canvas: Canvas) {
        canvas.drawColor(if (dark) 0xff14161a.toInt() else Color.WHITE)
        textPaint.color = if (dark) Color.LTGRAY else Color.DKGRAY
        message?.let {
            val pad = (24 * resources.displayMetrics.density).toInt()
            val text = StaticLayout.Builder.obtain(it, 0, it.length, textPaint, width - 2 * pad)
                .setAlignment(Layout.Alignment.ALIGN_CENTER)
                .build()
            canvas.save()
            canvas.translate(pad.toFloat(), (height - text.height) / 2f)
            text.draw(canvas)
            canvas.restore()
            return
        }
        val b = frame ?: return
        val fw = frameWindow ?: return
        val rect = RectF(
            (width / 2 + (fw.minX - cx) / upp).toFloat(),
            (height / 2 - (fw.maxY - cy) / upp).toFloat(),
            (width / 2 + (fw.maxX - cx) / upp).toFloat(),
            (height / 2 - (fw.minY - cy) / upp).toFloat(),
        )
        canvas.drawBitmap(b, null, rect, bitmapPaint)
    }

    private val scaler = ScaleGestureDetector(context, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
        override fun onScale(d: ScaleGestureDetector): Boolean {
            // Keep the point under the fingers where it is.
            val (fx, fy) = d.focusX - width / 2.0 to d.focusY - height / 2.0
            val wx = cx + fx * upp
            val wy = cy - fy * upp
            upp /= d.scaleFactor
            cx = wx - fx * upp
            cy = wy + fy * upp
            requestRender()
            return true
        }
    })

    private val gestures = GestureDetector(context, object : GestureDetector.SimpleOnGestureListener() {
        override fun onScroll(e1: MotionEvent?, e2: MotionEvent, dx: Float, dy: Float): Boolean {
            cx += dx * upp
            cy -= dy * upp
            requestRender()
            return true
        }

        override fun onDoubleTap(e: MotionEvent): Boolean {
            fit()
            return true
        }
    })

    override fun onTouchEvent(event: MotionEvent): Boolean {
        scaler.onTouchEvent(event)
        if (!scaler.isInProgress) gestures.onTouchEvent(event)
        return true
    }

    /** Mouse wheel (Waydroid, ChromeOS): zoom about the pointer. */
    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (event.action == MotionEvent.ACTION_SCROLL) {
            val f = Math.pow(1.2, event.getAxisValue(MotionEvent.AXIS_VSCROLL).toDouble())
            val (fx, fy) = event.x - width / 2.0 to event.y - height / 2.0
            val wx = cx + fx * upp
            val wy = cy - fy * upp
            upp /= f
            cx = wx - fx * upp
            cy = wy + fy * upp
            requestRender()
            return true
        }
        return super.onGenericMotionEvent(event)
    }
}
