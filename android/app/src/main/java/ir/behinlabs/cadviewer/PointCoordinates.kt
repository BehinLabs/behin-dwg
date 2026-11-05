package ir.behinlabs.cadviewer

import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.sin

/** Inverse of Affine::view on the drawing's Z=0 plane. */
internal fun drawingXY(x: Double, y: Double, azimuth: Double, elevation: Double): Pair<Double, Double>? {
    val a = Math.toRadians(azimuth)
    val se = sin(Math.toRadians(elevation))
    if (abs(se) < 1e-6) return null
    val up = y / se
    return (cos(a) * x - sin(a) * up) to (sin(a) * x + cos(a) * up)
}

/** The inverse of [drawingXY]: the navigated point (before any GPU offset) of drawing point (`x`, `y`, 0). */
internal fun viewXY(x: Double, y: Double, azimuth: Double, elevation: Double): Pair<Double, Double>? {
    val a = Math.toRadians(azimuth)
    val se = sin(Math.toRadians(elevation))
    if (abs(se) < 1e-6) return null
    val up = -sin(a) * x + cos(a) * y
    return (cos(a) * x + sin(a) * y) to up * se
}

/**
 * Projects a navigated-space snap back to pixels; offsets restore GPU world
 * coordinates. `world`: the snapped vertex's own drawing point when known (a
 * 3D end), which the readout shows instead of the point on Z=0 under it.
 */
internal fun Screen.idPointSnap(
    x: Double, y: Double, azimuth: Double, elevation: Double,
    offsetX: Double = 0.0, offsetY: Double = 0.0,
    world: Triple<Double, Double, Double>? = null,
    kind: uniffi.dwg_android.SnapKind? = null,
): IdPointSnap {
    val (px, py) = toPixel(x, y)
    val coordinate = world?.let { it.first to it.second }
        ?: drawingXY(x + offsetX, y + offsetY, azimuth, elevation)
    return IdPointSnap(px.toFloat(), py.toFloat(), coordinate, world?.third, kind)
}
