package ir.behinlabs.cadviewer

/**
 * What the ID Point shows for a drawing point: its coordinates in the chosen
 * units, its grid coordinates when the drawing is moved, turned or scaled onto
 * its coordinate system, and its latitude / longitude when that is known.
 */
data class Readout(val point: String, val grid: String?, val latLon: String?)

internal fun AppState.readout(x: Double, y: Double, z: Double?): Readout {
    val d = settings.coordinates
    val units = effectiveUnits(geoInfo, drawingGeo)
    val g = georef
    val placed = g?.hasCrs() == true
    val grid = g?.takeIf { !it.isIdentity() }?.grid(x, y)?.let { formatGrid(it.x, it.y, d) }
    val latLon = if (placed && d.showLatLon) g?.lonLat(x, y)?.let { formatLatLon(it.x, it.y, d) } else null
    return Readout(formatPoint(x, y, z, units, d, geographic = placed), grid, latLon)
}

/**
 * The system the drawing's own coordinates are in, for a GeoJSON/KML export:
 * only when nothing moves or scales them onto it (the export writes them as
 * they are).
 */
internal fun AppState.exportCrs(): String? = georef?.takeIf { it.hasCrs() && it.isIdentity() }?.crs()
