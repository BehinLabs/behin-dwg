package dev.dwg.viewer

import android.view.View
import uniffi.dwg_android.Drawing

/** A view that shows a drawing: on the GPU ([GlDrawingView]) or the CPU ([DrawingView]). */
interface Viewer {
    val view: View
    val drawing: Drawing?
    val layout: UInt
    var dark: Boolean

    /** A line to show over the view (preparing, an error), or null for none. */
    var onMessage: (String?) -> Unit

    fun show(d: Drawing, layout: UInt = 0u)

    /** Back to what the drawing opens at. */
    fun fit()

    /** The next fit zooms in this much more (for testing with adb). */
    fun zoomAfterFit(f: Double)

    /** The drawing's layer visibility changed. */
    fun layersChanged()
}
