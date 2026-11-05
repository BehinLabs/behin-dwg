package ir.behinlabs.cadviewer

import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.sin

/** A point of the drawing (drawing units); `z` when it has a height. */
data class DrawingPoint(val x: Double, val y: Double, val z: Double? = null)

/**
 * The device on the drawing: its point (and height, in drawing units, when
 * the fix has one), the direction of true north there (radians
 * counter-clockwise from the drawing's +X) and drawing units per metre.
 */
data class Here(
    val point: DrawingPoint,
    val north: Double,
    val unitsPerMetre: Double,
) {
    /** The drawing azimuth (degrees clockwise from +Y) of true north here. */
    val northAzimuth: Double get() = normDegrees(90.0 - Math.toDegrees(north))

    /** A true heading (degrees from true north) as a drawing azimuth. */
    fun drawingAzimuth(trueHeading: Double): Double = normDegrees(trueHeading + northAzimuth)
}

/**
 * The way from the device to a stakeout target: the offsets to walk (target
 * minus here, drawing units), the distance and drawing azimuth, and, with a
 * heading, the same split ahead / right of the device. `cutFill` is the
 * target's height minus the ground's: positive fills, negative cuts.
 */
data class Guidance(
    val dE: Double,
    val dN: Double,
    val distance: Double,
    /** Degrees clockwise from the drawing's +Y; null when on the target. */
    val azimuth: Double?,
    /** The target's direction relative to the heading (degrees, −180..180, clockwise). */
    val relative: Double?,
    val ahead: Double?,
    val right: Double?,
    val cutFill: Double?,
)

/**
 * Guidance from `here` to `target`; `headingAzimuth` is the device's heading
 * as a drawing azimuth ([Here.drawingAzimuth]), or null when unknown.
 */
fun stakeGuidance(here: DrawingPoint, target: DrawingPoint, headingAzimuth: Double?): Guidance {
    val dE = target.x - here.x
    val dN = target.y - here.y
    val distance = hypot(dE, dN)
    val azimuth = if (distance > 0) normDegrees(Math.toDegrees(atan2(dE, dN))) else null
    val relative = if (azimuth != null && headingAzimuth != null) norm180(azimuth - headingAzimuth) else null
    val rel = relative?.let(Math::toRadians)
    val cutFill = if (target.z != null && here.z != null) target.z - here.z else null
    return Guidance(
        dE = dE,
        dN = dN,
        distance = distance,
        azimuth = azimuth,
        relative = relative,
        ahead = rel?.let { distance * cos(it) },
        right = rel?.let { distance * sin(it) },
        cutFill = cutFill,
    )
}

/** Degrees in (−180, 180]. */
internal fun norm180(a: Double): Double {
    val n = normDegrees(a)
    return if (n > 180) n - 360 else n
}

/** The device's height in drawing units: the fix's metres over the drawing's metres per unit. */
internal fun heightInDrawing(f: Fix, unitMetres: Double?, unitsPerMetre: Double): Double? =
    f.height?.let { h -> unitMetres?.let { h / it } ?: (h * unitsPerMetre) }
