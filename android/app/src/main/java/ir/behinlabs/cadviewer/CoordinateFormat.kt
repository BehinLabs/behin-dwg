package ir.behinlabs.cadviewer

import java.util.Locale
import kotlin.math.abs
import kotlin.math.pow
import kotlin.math.round

/** Which coordinate is written first. */
enum class AxisOrder { EastNorth, NorthEast }

/** The unit lengths and coordinates are shown in. */
enum class LengthUnit(val metres: Double?) {
    /** The drawing's own units, unconverted. */
    Drawing(null),
    Metre(1.0),
    Foot(0.3048),
    UsFoot(1200.0 / 3937.0),
}

/** How longitude / latitude are written. */
enum class LatLonFormat { Dms, Decimal }

/** How coordinates are shown (Settings → Coordinates). */
data class CoordinateDisplay(
    val order: AxisOrder = AxisOrder.EastNorth,
    /** Decimals of a length (0..6). */
    val decimals: Int = 3,
    val unit: LengthUnit = LengthUnit.Drawing,
    val latLon: LatLonFormat = LatLonFormat.Dms,
    val showLatLon: Boolean = true,
    /** How Measure writes a direction. */
    val direction: DirectionFormat = DirectionFormat.Bearing,
) {
    init {
        require(decimals in 0..MAX_DECIMALS) { "decimals must be in 0..$MAX_DECIMALS, not $decimals" }
    }

    companion object {
        const val MAX_DECIMALS = 6
    }
}

/**
 * The drawing's units as far as they are known: metres per unit (null when
 * unitless) and their short name ("m", "US ft"; empty when unitless).
 */
data class DrawingUnits(val metres: Double?, val name: String)

/** Symbols of [LengthUnit]s other than [LengthUnit.Drawing] (not translated). */
internal fun LengthUnit.symbol(): String = when (this) {
    LengthUnit.Drawing -> ""
    LengthUnit.Metre -> "m"
    LengthUnit.Foot -> "ft"
    LengthUnit.UsFoot -> "US ft"
}

/**
 * A length in drawing units as shown: converted to [CoordinateDisplay.unit]
 * when the drawing's units are known, else left in drawing units. Returns the
 * value and the unit's symbol (empty when unknown).
 */
internal fun convertLength(value: Double, units: DrawingUnits, display: CoordinateDisplay): Pair<Double, String> {
    val target = display.unit.metres
    val from = units.metres
    return if (target == null || from == null) value to units.name
    else value * from / target to display.unit.symbol()
}

private fun fixed(value: Double, decimals: Int): String {
    // No "-0.000": a value that rounds to zero is written as zero.
    val scale = 10.0.pow(decimals)
    val rounded = round(value * scale) / scale
    return String.format(Locale.US, "%.${decimals}f", if (rounded == 0.0) 0.0 else rounded)
}

/** A length with its unit: `12.300 m`. */
internal fun formatLength(value: Double, units: DrawingUnits, display: CoordinateDisplay): String {
    val (v, unit) = convertLength(value, units, display)
    val text = fixed(v, display.decimals)
    return if (unit.isEmpty()) text else "$text $unit"
}

/**
 * A point as `E 512345.123  N 3912345.456  Z 12.300 m` (or N first), with
 * X/Y/Z instead of E/N when the drawing is not on a map (`geographic` false).
 */
internal fun formatPoint(
    x: Double, y: Double, z: Double?,
    units: DrawingUnits, display: CoordinateDisplay, geographic: Boolean,
): String {
    val (ex, unit) = convertLength(x, units, display)
    val ny = convertLength(y, units, display).first
    val (eLabel, nLabel, zLabel) = if (geographic) Triple("E", "N", "Z") else Triple("X", "Y", "Z")
    val e = "$eLabel ${fixed(ex, display.decimals)}"
    val n = "$nLabel ${fixed(ny, display.decimals)}"
    val parts = mutableListOf<String>()
    if (display.order == AxisOrder.EastNorth) parts += listOf(e, n) else parts += listOf(n, e)
    if (z != null) parts += "$zLabel ${fixed(convertLength(z, units, display).first, display.decimals)}"
    val text = parts.joinToString("   ")
    return if (unit.isEmpty()) text else "$text $unit"
}

/**
 * Grid coordinates (the coordinate system's own units, not converted), for a
 * drawing placed by a geolocation or a ground → grid factor.
 */
internal fun formatGrid(e: Double, n: Double, display: CoordinateDisplay): String {
    val es = "E ${fixed(e, display.decimals)}"
    val ns = "N ${fixed(n, display.decimals)}"
    return if (display.order == AxisOrder.EastNorth) "$es   $ns" else "$ns   $es"
}

/**
 * An angle in degrees as degrees, minutes and seconds with a hemisphere
 * letter: `35°21'12.346"N`. Rounding carries (59.9996″ → the next minute).
 */
internal fun formatDms(degrees: Double, positive: Char, negative: Char, secondDecimals: Int): String {
    require(secondDecimals in 0..8) { "secondDecimals must be in 0..8, not $secondDecimals" }
    val hemi = if (degrees < 0) negative else positive
    val scale = 10.0.pow(secondDecimals)
    // Whole units of the last written decimal of a second, so the carry is exact.
    val total = round(abs(degrees) * 3600.0 * scale).toLong()
    val perMinute = (60 * scale).toLong()
    val perDegree = 60 * perMinute
    val d = total / perDegree
    val m = (total % perDegree) / perMinute
    val s = (total % perMinute) / scale
    val sec = String.format(Locale.US, "%0${if (secondDecimals > 0) 3 + secondDecimals else 2}.${secondDecimals}f", s)
    return String.format(Locale.US, "%d°%02d'%s\"%c", d, m, sec, hemi)
}

/**
 * Latitude then longitude, as DMS (`35°21'12.3456"N  51°23'45.6789"E`) or
 * decimal degrees (`35.35342940°  51.39602190°`). Precision follows the
 * length decimals: 3 decimals of a metre ≈ 4 of a second ≈ 8 of a degree.
 */
internal fun formatLatLon(lon: Double, lat: Double, display: CoordinateDisplay): String = when (display.latLon) {
    LatLonFormat.Dms -> {
        val sd = (display.decimals + 1).coerceIn(1, 5)
        "${formatDms(lat, 'N', 'S', sd)}  ${formatDms(lon, 'E', 'W', sd)}"
    }
    LatLonFormat.Decimal -> {
        val dd = (display.decimals + 5).coerceIn(6, 9)
        "${fixed(lat, dd)}°  ${fixed(lon, dd)}°"
    }
}

/**
 * `s` as a left-to-right island (LRI … PDI): a number with its unit, or a
 * bearing, keeps its order in a right-to-left line ("12.300 m", not
 * "m 12.300"), while the line itself stays right-to-left.
 */
internal fun ltr(s: String): String = "\u2066$s\u2069"
