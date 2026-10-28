package dev.dwg.viewer

import android.view.View
import uniffi.dwg_android.ScreenView

/** Where the drawing is looked at: the part on screen and the angle (degrees). */
data class ViewPoint(val view: ScreenView, val azimuth: Double, val elevation: Double)

/**
 * The views to go back to, and to go forward to again (as the desktop's
 * Back and Forward). A view is recorded once it has stayed as it is for
 * [SETTLE_MS], so a pan or a pinch is one step, not hundreds.
 * Main thread only.
 */
class ViewHistory(
    private val host: View,
    private val current: () -> ViewPoint,
    private val apply: (ViewPoint) -> Unit,
    private val changed: () -> Unit,
) {
    private val back = ArrayDeque<ViewPoint>()
    private val forward = ArrayDeque<ViewPoint>()

    /** The last view recorded: where Back and Forward start from. */
    private var committed: ViewPoint? = null
    private val settle = Runnable { commit() }

    val canBack get() = back.isNotEmpty()
    val canForward get() = forward.isNotEmpty()

    /** A new drawing or layout: nothing to go back to yet. */
    fun reset() {
        host.removeCallbacks(settle)
        back.clear()
        forward.clear()
        committed = null
        changed()
    }

    /** The view may have changed: record it once it settles. */
    fun touch() {
        host.removeCallbacks(settle)
        host.postDelayed(settle, SETTLE_MS)
    }

    private fun commit() {
        val now = current()
        val from = committed
        committed = now
        // The first view after a reset is the starting point, not a change.
        if (from == null || from == now) return
        back.addLast(from)
        if (back.size > MAX_STEPS) back.removeFirst()
        forward.clear()
        changed()
    }

    fun goBack() = go(back, forward)

    fun goForward() = go(forward, back)

    private fun go(from: ArrayDeque<ViewPoint>, to: ArrayDeque<ViewPoint>) {
        // A pending change is recorded first, so that Back returns to it.
        host.removeCallbacks(settle)
        if (committed != current()) commit()
        val target = from.removeLastOrNull() ?: return
        committed?.let(to::addLast)
        committed = target
        apply(target)
        changed()
    }

    companion object {
        const val SETTLE_MS = 400L
        const val MAX_STEPS = 100
    }
}
