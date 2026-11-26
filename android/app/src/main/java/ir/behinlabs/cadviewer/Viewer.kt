package ir.behinlabs.cadviewer

import android.view.View
import uniffi.dwg_android.Angle
import uniffi.dwg_android.Drawing
import uniffi.dwg_android.ScreenView
import uniffi.dwg_android.SnapKind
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

    /**
     * Lets go of the drawing and everything built of it (scenes, overlays,
     * frames, GPU buffers): the drawing was closed, or another is about to be
     * opened. Work still running for it is dropped when it returns. The caller
     * closes the [Drawing] itself. Shows the blank background until [show].
     */
    fun clear()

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

    /** Finds a nearby snap of [snapModes] off the UI thread, returning on the UI thread. */
    fun snapPoint(x: Float, y: Float, result: (IdPointSnap?) -> Unit)

    /** [SnapMode] bits that [snapPoint] and [measureAt] snap to. */
    var snapModes: Int

    /** The point measured from (navigated view), for a perpendicular snap. */
    var measureFrom: Pair<Double, Double>?

    /** The angle the drawing is seen from (for a picture export). */
    fun angle(): Angle

    /** The views visited, to step back and forward through. */
    val history: ViewHistory

    /** [history] gained or lost a step to go to. */
    var onHistoryChanged: () -> Unit

    /** While set, a tap gives a point to measure with ([onMeasurePoint]) instead of picking. */
    var measuring: Boolean

    /**
     * A point of the view to measure from or to. At once the tap itself
     * (`snap` null); then the point the tap snapped to, which replaces it.
     * Both carry the tap's number (see [nextTap]): taps come faster than
     * snaps, so a snap names the tap it refines.
     */
    var onMeasurePoint: (x: Double, y: Double, snap: SnapInfo?, tap: Long) -> Unit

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

    /** Draws this map under the drawing (null: none); call again when its tiles change. */
    fun setBasemap(map: uniffi.dwg_android.Basemap?)

    /** The drawing's layer visibility changed. */
    fun layersChanged()

    /**
     * The navigated-view point that shows drawing point (`x`, `y`) on the
     * Z=0 plane (the inverse of [coordinateAt]); null for an edge-on view or
     * before the drawing is built.
     */
    fun viewPointOf(x: Double, y: Double): Pair<Double, Double>?

    /** Drawing XY on the Z=0 plane of a navigated-view point (`vx`, `vy`), the inverse of [viewPointOf]. */
    fun drawingPointOf(vx: Double, vy: Double): Pair<Double, Double>?

    /**
     * Centres the view on navigated point (`x`, `y`) at the same scale, turned
     * to `rotation` (radians, as [ScreenView.rotation]) when given and the
     * view is a plan. For following the device: not a step of [history].
     */
    fun lookAt(x: Double, y: Double, rotation: Double? = null)

    /** While set, a tap gives its pixel here instead of measuring or picking (choosing a stakeout target). */
    var onPointTap: ((Float, Float) -> Unit)?

    /** A finger dragged the view along (not a zoom or a turn): following the device stops. */
    var onUserPan: () -> Unit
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
    /** What it snapped to (the marker's shape). */
    val kind: SnapKind? = null,
)

/** What a measure tap snapped to, and its height when the entity says. */
data class SnapInfo(val kind: SnapKind, val z: Double?)

private val taps = java.util.concurrent.atomic.AtomicLong()

/** A new tap's number, unique for the app's run (a viewer that is swapped keeps no count of its own). */
fun nextTap(): Long = taps.incrementAndGet()
