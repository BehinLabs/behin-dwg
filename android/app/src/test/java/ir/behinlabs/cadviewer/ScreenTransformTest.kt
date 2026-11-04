package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.dwg_android.ScreenView

class ScreenTransformTest {
    private val rotations = listOf(0.0, 0.7, -1.4, Math.PI / 2, 3.0)

    @Test fun toPixelInvertsFromPixelAtEveryTurn() {
        for (rotation in rotations) {
            val view = ScreenView(300.0, -450.0, 2.5, rotation)
            for ((px, py) in listOf(610.0 to 190.0, 0.0 to 0.0, 800.0 to 600.0, 400.0 to 300.0)) {
                val (x, y) = view.fromPixel(px, py, 800, 600)
                val (bx, by) = view.toPixel(x, y, 800, 600)
                assertEquals("x at $rotation", px, bx, 1e-9)
                assertEquals("y at $rotation", py, by, 1e-9)
            }
        }
    }

    @Test fun fromPixelMatchesTheNativeScreenPoint() {
        // crates/dwg-android `screen_point`, which tap picking and snapping use.
        for (rotation in rotations) {
            val view = ScreenView(12.0, 34.0, 0.25, rotation)
            val (sn, cs) = Math.sin(rotation) to Math.cos(rotation)
            val dx = (100.0 - 400.0) * 0.25
            val dy = (300.0 - 50.0) * 0.25
            val (x, y) = view.fromPixel(100.0, 50.0, 800, 600)
            assertEquals(12.0 + cs * dx + sn * dy, x, 1e-12)
            assertEquals(34.0 - sn * dx + cs * dy, y, 1e-12)
        }
    }

    /** The measure and selection overlays drew a turned view mirrored about the centre. */
    @Test fun aQuarterTurnPutsDrawingEastAtScreenNorth() {
        val screen = Screen(ScreenView(0.0, 0.0, 1.0, Math.PI / 2), 800, 600)
        val (px, py) = screen.toPixel(100.0, 0.0)
        assertEquals(400.0, px, 1e-9)
        assertEquals(200.0, py, 1e-9)
    }
}
