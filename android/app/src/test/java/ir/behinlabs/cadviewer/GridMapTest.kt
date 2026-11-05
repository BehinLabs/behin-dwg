package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Test

class GridMapTest {
    private val mm = DrawingUnits(0.001, "mm")

    @Test fun withNothingPlacingTheDrawingTheInverseIsTheDrawings() {
        val inv = gridInverse(GridMap.identity(mm), DrawingPoint(0.0, 0.0), DrawingPoint(3.0, 4.0))
        assertEquals(5.0, inv.horizontal, 1e-12)
        assertEquals(3.0, inv.dE, 1e-12)
        assertEquals(mm, GridMap.identity(mm).units)
    }

    @Test fun aTurnedFrameGivesGridNorthAndGridUnits() {
        // The drawing's +X is grid north, 1 mm a unit: drawing +X 1000 is 1 m north.
        val grid = GridMap({ x, y -> 500_000.0 - y * 0.001 to 1000.0 + x * 0.001 }, 0.001, DrawingUnits(1.0, "m"))
        val inv = gridInverse(grid, DrawingPoint(0.0, 0.0, 0.0), DrawingPoint(1000.0, 0.0, 500.0))
        assertEquals(1.0, inv.horizontal, 1e-9)
        assertEquals(0.0, inv.dE, 1e-9)
        assertEquals(1.0, inv.dN, 1e-9)
        assertEquals(0.0, inv.azimuth!!, 1e-9)
        assertEquals(0.5, inv.dZ!!, 1e-12)
        // Straight up the drawing (+Y) is grid west.
        assertEquals(270.0, gridInverse(grid, DrawingPoint(0.0, 0.0), DrawingPoint(0.0, 10.0)).azimuth!!, 1e-9)
    }
}
