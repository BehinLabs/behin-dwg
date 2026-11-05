package ir.behinlabs.cadviewer

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.os.SystemClock
import android.view.Choreographer
import uniffi.dwg_android.Angle
import uniffi.dwg_android.Drawing
import android.view.MotionEvent
import android.view.View
import kotlin.math.hypot

/** Only the circular handle claims touches; elsewhere gestures reach the drawing. */
class IdPointView(
    context: Context,
    private val viewer: () -> Viewer?,
    /** The lines shown for a drawing point (X, Y, optional Z). */
    private val readout: (Double, Double, Double?) -> Readout,
) : View(context) {
    private val dp = resources.displayMetrics.density
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val arrow = Path()
    private val radius = 24 * dp
    private val reach = 64 * dp
    private val accent = Color.rgb(0, 210, 235)
    private var cx = 0f
    private var cy = 0f
    private var pointer = -1
    private var lastX = 0f
    private var lastY = 0f

    private data class Probe(
        val screen: Screen?, val angle: Angle, val drawing: Drawing?, val layout: UInt,
        val revision: Long, val x: Float, val y: Float,
    )
    private var snap: IdPointSnap? = null
    private val gate = SnapGate<Probe>()
    private var drawn: Probe? = null

    private fun probe(v: Viewer) =
        Probe(v.screen(), v.angle(), v.drawing, v.layout, v.sceneRevision, cx + reach, cy - reach)

    private fun updateSnap(v: Viewer, current: Probe) {
        if (!gate.isAnswered(current)) snap = null
        // Only a probe not answered yet (moved, navigated, or its scene or
        // layers changed), one query at a time, at most 20/s.
        if (!gate.tryStart(current, SystemClock.uptimeMillis())) return
        v.snapPoint(current.x, current.y) { found ->
            // Late results from a drag or navigation are dropped.
            val fresh = isAttachedToWindow && viewer() === v && probe(v) == current
            gate.finish(if (fresh) current else null)
            if (fresh) snap = found
            invalidate()
        }
    }

    // Samples navigation (pinch, fit, view history) and scene changes each
    // frame, but redraws and queries only when the probe changed or awaits
    // its snap: a still ID Point costs one comparison a frame.
    private val frame = object : Choreographer.FrameCallback {
        override fun doFrame(frameTimeNanos: Long) {
            if (!isAttachedToWindow) return
            viewer()?.let { v ->
                val current = probe(v)
                if (current != drawn || !gate.isAnswered(current)) invalidate()
            }
            Choreographer.getInstance().postFrameCallback(this)
        }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        Choreographer.getInstance().postFrameCallback(frame)
    }

    override fun onDetachedFromWindow() {
        Choreographer.getInstance().removeFrameCallback(frame)
        super.onDetachedFromWindow()
    }

    init {
        contentDescription = context.getString(R.string.id_point_drag)
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_YES
        isFocusable = true
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        if (oldw == 0 || oldh == 0) {
            cx = w / 2f - reach
            cy = h / 2f + reach
        }
        constrain()
    }

    private fun constrain() {
        cx = cx.coerceIn(radius, maxOf(radius, width - reach - 12 * dp))
        cy = cy.coerceIn(reach + 100 * dp, maxOf(reach + 100 * dp, height - 100 * dp))
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                if (hypot(event.x - cx, event.y - cy) > radius + 8 * dp) return false
                pointer = event.getPointerId(0)
                lastX = event.x
                lastY = event.y
                parent.requestDisallowInterceptTouchEvent(true)
            }
            MotionEvent.ACTION_MOVE -> {
                val i = event.findPointerIndex(pointer)
                if (i < 0) return false
                cx += event.getX(i) - lastX
                cy += event.getY(i) - lastY
                lastX = event.getX(i)
                lastY = event.getY(i)
                constrain()
                invalidate()
            }
            MotionEvent.ACTION_POINTER_UP -> {
                if (event.getPointerId(event.actionIndex) == pointer) finishDrag()
            }
            MotionEvent.ACTION_UP -> { finishDrag(); performClick() }
            MotionEvent.ACTION_CANCEL -> finishDrag()
        }
        return true
    }

    private fun finishDrag() {
        pointer = -1
        parent.requestDisallowInterceptTouchEvent(false)
    }

    override fun performClick(): Boolean { super.performClick(); return true }

    override fun onDraw(canvas: Canvas) {
        val v = viewer() ?: return
        val current = probe(v)
        drawn = current
        updateSnap(v, current)
        val snapped = snap
        val tipX = snapped?.x ?: (cx + reach)
        val tipY = snapped?.y ?: (cy - reach)
        val point = if (snapped != null) snapped.coordinate else v.coordinateAt(tipX, tipY)
        val z = snapped?.z
        val lines = point?.let {
            val r = readout(it.first, it.second, z)
            listOfNotNull(
                r.point,
                r.grid?.let { g -> context.getString(R.string.grid_readout, g) },
                r.latLon,
            )
        } ?: listOf(context.getString(R.string.id_point_edge_on))
        val oblique = kotlin.math.abs(v.angle().elevation - 90.0) > 0.001
        val kind = snapped?.kind
        val caption = when {
            // What it snapped to; a 3D point is its own, not one on the plane.
            kind != null && (z != null || !oblique) ->
                context.getString(R.string.snapped_to, context.getString(SnapMode.of(kind).label))
            kind != null -> context.getString(R.string.snapped_to_plane, context.getString(SnapMode.of(kind).label))
            else -> context.getString(when {
                z != null -> R.string.id_point_snapped
                snapped != null && oblique -> R.string.id_point_snapped_plane
                snapped != null -> R.string.id_point_snapped
                oblique -> R.string.id_point_plane
                else -> R.string.id_point_drag
            })
        }
        paint.textSize = 13 * resources.displayMetrics.scaledDensity
        val padding = 12 * dp
        val lineHeight = 19 * dp
        val textWidth = (lines + caption).maxOf { paint.measureText(it) }
        val boxWidth = minOf(width - 16 * dp, textWidth + padding * 2)
        val boxHeight = 14 * dp + lineHeight * (lines.size + 1)
        val left = (tipX - boxWidth / 2).coerceIn(8 * dp, maxOf(8 * dp, width - boxWidth - 8 * dp))
        // Above the tip, or below it when it would leave the screen's top.
        val above = tipY - 32 * dp - boxHeight
        val top = if (above >= 8 * dp) above else tipY + 24 * dp
        paint.style = Paint.Style.FILL
        paint.color = Color.argb(217, 20, 30, 38)
        canvas.drawRoundRect(left, top, left + boxWidth, top + boxHeight, 10 * dp, 10 * dp, paint)
        canvas.save()
        canvas.clipRect(left, top, left + boxWidth, top + boxHeight)
        paint.color = Color.WHITE
        lines.forEachIndexed { i, line -> canvas.drawText(line, left + padding, top + 21 * dp + i * lineHeight, paint) }
        paint.color = accent
        canvas.drawText(caption, left + padding, top + 21 * dp + lines.size * lineHeight, paint)
        canvas.restore()
        for (outline in listOf(true, false)) {
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = (if (outline) 3.5f else 1.25f) * dp
            paint.color = if (outline) Color.rgb(20, 30, 38) else accent
            canvas.drawLine(cx + radius * 0.71f, cy - radius * 0.71f, tipX, tipY, paint)
            arrow.reset()
            arrow.moveTo(tipX - 12 * dp, tipY + 2 * dp)
            arrow.lineTo(tipX, tipY)
            arrow.lineTo(tipX - 2 * dp, tipY + 12 * dp)
            canvas.drawPath(arrow, paint)
        }
        if (snapped != null) {
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = 1.25f * dp
            paint.color = accent
            val r = 5 * dp
            // The snap's own marker (an end's square, a centre's circle…).
            for (s in snapGlyph(snapped.kind ?: uniffi.dwg_android.SnapKind.END)) {
                canvas.drawLine(tipX + s[0] * r, tipY + s[1] * r, tipX + s[2] * r, tipY + s[3] * r, paint)
            }
        }
        paint.style = Paint.Style.FILL
        paint.color = Color.argb(217, 44, 155, 174)
        canvas.drawCircle(cx, cy, radius, paint)
        paint.style = Paint.Style.STROKE
        paint.strokeWidth = 1.25f * dp
        paint.color = accent
        canvas.drawCircle(cx, cy, radius, paint)
        paint.color = Color.rgb(10, 35, 43)
        canvas.drawLine(cx - 7 * dp, cy, cx + 7 * dp, cy, paint)
        canvas.drawLine(cx, cy - 7 * dp, cx, cy + 7 * dp, paint)
    }
}
