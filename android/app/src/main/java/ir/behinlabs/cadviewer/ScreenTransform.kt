package ir.behinlabs.cadviewer

import kotlin.math.cos
import kotlin.math.sin
import uniffi.dwg_android.ScreenView

/*
 * The one mapping between the navigated view and screen pixels (y down).
 * A view turned by `rotation` shows the drawing turned the same way on
 * screen: pixel -> view unturns by R(-rotation) (as `screen_point` in
 * crates/dwg-android does), view -> pixel turns by R(rotation).
 */

/** The point of the view under pixel (`px`, `py`) of a `width` x `height` surface. */
internal fun ScreenView.fromPixel(px: Double, py: Double, width: Int, height: Int): Pair<Double, Double> {
    val sx = (px - width / 2.0) * unitsPerPixel
    val sy = (height / 2.0 - py) * unitsPerPixel
    val (sn, cs) = sin(rotation) to cos(rotation)
    return (centerX + cs * sx + sn * sy) to (centerY - sn * sx + cs * sy)
}

/** The pixel (y down) of a `width` x `height` surface showing the view's point (`x`, `y`). */
internal fun ScreenView.toPixel(x: Double, y: Double, width: Int, height: Int): Pair<Double, Double> {
    val dx = x - centerX
    val dy = y - centerY
    val (sn, cs) = sin(rotation) to cos(rotation)
    return (width / 2.0 + (cs * dx - sn * dy) / unitsPerPixel) to
        (height / 2.0 - (sn * dx + cs * dy) / unitsPerPixel)
}

internal fun Screen.toPixel(x: Double, y: Double): Pair<Double, Double> = view.toPixel(x, y, width, height)
