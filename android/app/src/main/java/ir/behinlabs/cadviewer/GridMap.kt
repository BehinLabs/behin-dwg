package ir.behinlabs.cadviewer

import uniffi.dwg_android.Georef

/**
 * How drawing points map onto the grid the ID Point shows (`Georef.grid`):
 * the plane mapping, the height scale, and the units grid lengths are in.
 * The identity when nothing moves, turns or scales the drawing, so what
 * reads grid coordinates reads the drawing's own then.
 */
class GridMap(
    val toGrid: (x: Double, y: Double) -> Pair<Double, Double>,
    /** Grid units per drawing unit, for a height. */
    val heightScale: Double,
    val units: DrawingUnits,
) {
    fun point(p: DrawingPoint): DrawingPoint {
        val (e, n) = toGrid(p.x, p.y)
        return DrawingPoint(e, n, p.z?.let { it * heightScale })
    }

    companion object {
        fun identity(units: DrawingUnits) = GridMap({ x, y -> x to y }, 1.0, units)
    }
}

/**
 * The grid of [georef] for a drawing in [units]: its own units when the
 * georef puts grid coordinates in the system's units, else the drawing's.
 */
internal fun gridMap(georef: Georef?, units: DrawingUnits): GridMap {
    val g = georef?.takeIf { !it.isIdentity() } ?: return GridMap.identity(units)
    val gridUnits = g.gridUnitMetres()?.let { DrawingUnits(it, if (it == 1.0) "m" else "") } ?: units
    return GridMap({ x, y -> g.grid(x, y).let { it.x to it.y } }, g.gridScale(), gridUnits)
}

/** The grid of the open drawing (see [gridMap]). */
internal fun AppState.gridMap(): GridMap = gridMap(georef, effectiveUnits(geoInfo, drawingGeo))

/** The inverse of two drawing points on [grid]: as the grid's ΔE, ΔN and azimuth. */
internal fun gridInverse(grid: GridMap, a: DrawingPoint, b: DrawingPoint): Inverse {
    val (p, q) = grid.point(a) to grid.point(b)
    return inverse(p.x, p.y, p.z, q.x, q.y, q.z)
}
