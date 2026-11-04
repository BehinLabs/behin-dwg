package ir.behinlabs.cadviewer

import android.view.View
import uniffi.dwg_android.Angle
import uniffi.dwg_android.Drawing
import uniffi.dwg_android.ScreenView
import uniffi.dwg_android.Window

/** A view that shows a drawing: on the GPU ([GlDrawingView]) or the CPU ([DrawingView]). */
interface Viewer {
    val view: View
    val drawing: Drawing?
    val layout: UInt
    var dark: Boolean

    /** A line to show over the view (preparing, an error), or null for none. */
    var onMessage: (Notice?) -> Unit

    /** The entity under a tap, and the rectangle holding it (in the view the
     *  app navigates), or nulls when nothing is there. */
    var onPicked: ((ULong?, Window?) -> Unit)

    /** [onPicked] again for a selection's box, after the drawing was rebuilt. */
    var onSelectionWindow: ((ULong, Window?) -> Unit)

    fun show(d: Drawing, layout: UInt = 0u)

    /** Looks for an entity under a tap at a pixel of the view. */
    fun pickAt(x: Float, y: Float)

    /** The rectangle holding an entity (see [onSelectionWindow]). */
    fun selectionWindow(handle: ULong)

    /** The view on screen now, and the surface's size in pixels. */
    fun screen(): Screen?

    /** Drawing XY under this pixel, on the Z=0 plane; null for an edge-on view. */
    fun coordinateAt(x: Float, y: Float): Pair<Double, Double>?

    /** Changes whenever what [snapPoint] snaps to may have: a new scene, layers, isolate or hide. */
    val sceneRevision: Long

    /** Finds a nearby vertex/endpoint off the UI thread, returning on the UI thread. */
    fun snapPoint(x: Float, y: Float, result: (IdPointSnap?) -> Unit)

    /** The angle the drawing is seen from (for a picture export). */
    fun angle(): Angle

    /** The views visited, to step back and forward through. */
    val history: ViewHistory

    /** [history] gained or lost a step to go to. */
    var onHistoryChanged: () -> Unit

    /** While set, a tap gives a point to measure with ([onMeasurePoint]) instead of picking. */
    var measuring: Boolean

    /**
     * A point of the view to measure from or to. At once the tap itself; then,
     * with `refined`, the vertex the tap snapped to, which replaces it.
     */
    var onMeasurePoint: (x: Double, y: Double, refined: Boolean) -> Unit

    /** Looks for the point to measure at a tap at a pixel of the view. */
    fun measureAt(x: Float, y: Float)

    /** Draws this entity in the selection colour (null: none). */
    fun setSelected(handle: ULong?)

    /** Zooms to a rectangle of the navigated space (an entity's box). */
    fun zoomTo(window: Window)

    /** Back to what the drawing opens at. */
    fun fit()

    /** The next fit zooms in this much more (for testing with adb). */
    fun zoomAfterFit(f: Double)

    /**
     * The drawing's shown entities changed (isolate, hide): rebuilt in place,
     * keeping the view and its history. `fit` shows all of what is left;
     * `restore` goes back to a view saved before.
     */
    fun refresh(fit: Boolean = false, restore: ViewPoint? = null)

    /** The drawing's layer visibility changed. */
    fun layersChanged()
}

/** What a [Viewer] shows: the view and the surface's pixel size. */
data class Screen(val view: ScreenView, val width: Int, val height: Int)

/**
 * A snapped arrow tip in screen pixels and its drawing XY: the vertex's own
 * when [z] is known (a 3D end), else the point on Z=0 under it.
 */
data class IdPointSnap(
    val x: Float,
    val y: Float,
    val coordinate: Pair<Double, Double>?,
    val z: Double? = null,
)
