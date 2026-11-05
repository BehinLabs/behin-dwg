package ir.behinlabs.cadviewer

import java.util.Locale
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.hypot
import kotlin.math.round
import kotlin.math.sqrt

/** How a direction is written: a quadrant bearing (N 45°30'15" E) or a whole-circle azimuth (045°30'15"). */
enum class DirectionFormat { Bearing, Azimuth }

/**
 * Between two points of a plan (drawing units): the horizontal distance,
 * the changes in east, north and height, and the azimuth (degrees clockwise
 * from north). With both heights: the slope distance and grade.
 */
data class Inverse(
    val horizontal: Double,
    val dE: Double,
    val dN: Double,
    val dZ: Double?,
    val slope: Double?,
    /** Rise over run, in percent; null when level ground has no run. */
    val gradePercent: Double?,
    /** 0 ≤ azimuth < 360; null for two points on top of each other. */
    val azimuth: Double?,
)

fun inverse(e1: Double, n1: Double, z1: Double?, e2: Double, n2: Double, z2: Double?): Inverse {
    val dE = e2 - e1
    val dN = n2 - n1
    val h = hypot(dE, dN)
    val dZ = if (z1 != null && z2 != null) z2 - z1 else null
    val az = if (h == 0.0) null else Math.toDegrees(atan2(dE, dN)).let { if (it < 0) it + 360.0 else it }.let { if (it >= 360.0) 0.0 else it }
    return Inverse(
        horizontal = h,
        dE = dE,
        dN = dN,
        dZ = dZ,
        slope = dZ?.let { sqrt(h * h + it * it) },
        gradePercent = dZ?.takeIf { h > 0 }?.let { 100.0 * it / h },
        azimuth = az,
    )
}

/** Degrees, minutes and whole seconds of an angle (0 ≤ a), carried exactly. */
private fun dms(a: Double): Triple<Long, Long, Long> {
    val total = round(a * 3600.0).toLong()
    return Triple(total / 3600, (total % 3600) / 60, total % 60)
}

/** An azimuth as `045°30'15"` (whole seconds; 360° written as 000°). */
fun formatAzimuth(azimuth: Double): String {
    val (d, m, s) = dms(azimuth)
    return String.format(Locale.US, "%03d°%02d'%02d\"", d % 360, m, s)
}

/** An azimuth as a quadrant bearing: `N 45°30'15" E`, `S 0°00'00" W`… */
fun formatBearing(azimuth: Double): String {
    val a = ((azimuth % 360.0) + 360.0) % 360.0
    val (ns, ew, angle) = when {
        a <= 90.0 -> Triple('N', 'E', a)
        a <= 180.0 -> Triple('S', 'E', 180.0 - a)
        a <= 270.0 -> Triple('S', 'W', a - 180.0)
        else -> Triple('N', 'W', 360.0 - a)
    }
    val (d, m, s) = dms(angle)
    return String.format(Locale.US, "%c %d°%02d'%02d\" %c", ns, d, m, s, ew)
}

fun formatDirection(azimuth: Double, format: DirectionFormat): String =
    if (format == DirectionFormat.Bearing) formatBearing(azimuth) else formatAzimuth(azimuth)

/**
 * The angle at [vertex] between the rays to [a] and to [b], in degrees in
 * [0, 180]; null when an arm has no length. Relative to the vertex, so big
 * coordinates keep their precision.
 */
fun vertexAngle(a: Pair<Double, Double>, vertex: Pair<Double, Double>, b: Pair<Double, Double>): Double? {
    val (ax, ay) = a.first - vertex.first to a.second - vertex.second
    val (bx, by) = b.first - vertex.first to b.second - vertex.second
    if (hypot(ax, ay) == 0.0 || hypot(bx, by) == 0.0) return null
    // atan2 of the cross and the dot stays exact near 0° and 180°, where acos does not.
    return Math.toDegrees(atan2(abs(ax * by - ay * bx), ax * bx + ay * by))
}

/** An angle as `45°30'15"` (whole seconds). */
fun formatAngle(degrees: Double): String {
    val (d, m, s) = dms(degrees)
    return String.format(Locale.US, "%d°%02d'%02d\"", d, m, s)
}

/** The area (shoelace, unsigned) and perimeter of a ring of points. */
fun polygonAreaPerimeter(points: List<Pair<Double, Double>>): Pair<Double, Double> {
    val n = points.size
    if (n < 2) return 0.0 to 0.0
    var twice = 0.0
    var perimeter = 0.0
    // Relative to the first point: big coordinates keep their precision.
    val (ox, oy) = points[0]
    for (i in 0 until n) {
        val (x1, y1) = points[i]
        val (x2, y2) = points[(i + 1) % n]
        twice += (x1 - ox) * (y2 - oy) - (x2 - ox) * (y1 - oy)
        if (n > 2 || i == 0) perimeter += hypot(x2 - x1, y2 - y1)
    }
    return abs(twice) / 2.0 to perimeter
}

/**
 * An area in drawing units² as shown: in m² and hectares, or ft² and acres,
 * after [CoordinateDisplay.unit]; left in drawing units² when the drawing's
 * units are not known.
 */
fun formatArea(area: Double, units: DrawingUnits, display: CoordinateDisplay): String {
    val decimals = display.decimals.coerceAtMost(3)
    fun f(v: Double, d: Int = decimals) = String.format(Locale.US, "%.${d}f", v)
    val from = units.metres ?: return if (units.name.isEmpty()) f(area) else "${f(area)} ${units.name}²"
    val m2 = area * from * from
    return when (display.unit) {
        LengthUnit.Foot, LengthUnit.UsFoot -> {
            val ft = display.unit.metres!!
            // An acre is 43,560 square feet of the foot it is measured in.
            "${f(m2 / (ft * ft))} ${display.unit.symbol()}²  ·  ${f(m2 / (ft * ft) / 43_560.0, 4)} ac"
        }
        LengthUnit.Metre -> "${f(m2)} m²  ·  ${f(m2 / 10_000.0, 4)} ha"
        // In the drawing's own units, with hectares when they are known.
        LengthUnit.Drawing -> "${f(area)} ${units.name}²  ·  ${f(m2 / 10_000.0, 4)} ha"
    }
}
