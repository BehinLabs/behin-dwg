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

/** Projects a navigated-space snap back to pixels; offsets restore GPU world coordinates. */
internal fun Screen.idPointSnap(
    x: Double, y: Double, azimuth: Double, elevation: Double,
    offsetX: Double = 0.0, offsetY: Double = 0.0,
): IdPointSnap {
    val (px, py) = toPixel(x, y)
    return IdPointSnap(px.toFloat(), py.toFloat(), drawingXY(x + offsetX, y + offsetY, azimuth, elevation))
}
