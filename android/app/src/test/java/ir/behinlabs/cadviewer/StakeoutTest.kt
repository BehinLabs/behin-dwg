package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class StakeoutTest {
    private fun near(expected: Double, actual: Double?, tol: Double = 1e-9) = assertEquals(expected, actual!!, tol)

    @Test fun offsetsAreTargetMinusHere() {
        val g = stakeGuidance(DrawingPoint(100.0, 200.0), DrawingPoint(99.6, 201.2), null)
        near(-0.4, g.dE)
        near(1.2, g.dN)
        near(Math.hypot(0.4, 1.2), g.distance)
        // North-north-west.
        near(360 - Math.toDegrees(Math.atan2(0.4, 1.2)), g.azimuth)
        assertNull(g.relative)
        assertNull(g.ahead)
        assertNull(g.cutFill)
    }

    @Test fun headingSplitsTheWayAheadAndAside() {
        // Facing east, the target 3 north and 4 east: ahead 4, left 3.
        val g = stakeGuidance(DrawingPoint(0.0, 0.0), DrawingPoint(4.0, 3.0), 90.0)
        near(4.0, g.ahead)
        near(-3.0, g.right)
        near(Math.toDegrees(Math.atan2(4.0, 3.0)) - 90, g.relative)
        // Behind and to the right when facing north-west.
        val b = stakeGuidance(DrawingPoint(0.0, 0.0), DrawingPoint(1.0, -1.0), 315.0)
        near(-Math.sqrt(2.0), b.ahead)
        near(0.0, b.right, 1e-12)
        near(180.0, kotlin.math.abs(b.relative!!))
    }

    @Test fun cutAndFillNeedBothHeights() {
        near(0.25, stakeGuidance(DrawingPoint(0.0, 0.0, 10.0), DrawingPoint(1.0, 1.0, 10.25), null).cutFill)
        near(-0.5, stakeGuidance(DrawingPoint(0.0, 0.0, 10.0), DrawingPoint(1.0, 1.0, 9.5), null).cutFill)
        assertNull(stakeGuidance(DrawingPoint(0.0, 0.0), DrawingPoint(1.0, 1.0, 9.5), null).cutFill)
    }

    @Test fun onTheTargetThereIsNoDirection() {
        val g = stakeGuidance(DrawingPoint(5.0, 5.0), DrawingPoint(5.0, 5.0), 10.0)
        near(0.0, g.distance)
        assertNull(g.azimuth)
        assertNull(g.relative)
    }

    @Test fun trueHeadingsBecomeDrawingAzimuths() {
        // +Y is true north: nothing changes.
        near(30.0, Here(DrawingPoint(0.0, 0.0), Math.PI / 2, 1.0).drawingAzimuth(30.0))
        // True north is the drawing's +X (azimuth 90): facing true north is facing azimuth 90.
        near(90.0, Here(DrawingPoint(0.0, 0.0), 0.0, 1.0).drawingAzimuth(0.0))
        // True north 1° west of +Y (east of a UTM zone's meridian).
        near(359.0, Here(DrawingPoint(0.0, 0.0), Math.PI / 2 + Math.toRadians(1.0), 1.0).drawingAzimuth(0.0), 1e-9)
    }

    @Test fun heightsGoToDrawingUnits() {
        val f = Fix(0.0, 0.0, altitude = 120.0, mslAltitude = 100.0)
        near(100_000.0, heightInDrawing(f, 0.001, 999.6))
        // Unknown units: the drawing's scale stands in.
        near(99_960.0, heightInDrawing(f, null, 999.6), 1e-6)
        assertNull(heightInDrawing(Fix(0.0, 0.0), 1.0, 1.0))
        assertEquals(false, f.ellipsoidal)
        assertEquals(true, Fix(0.0, 0.0, altitude = 120.0).ellipsoidal)
    }

    @Test fun signedLengths() {
        val m = DrawingUnits(1.0, "m")
        val d = CoordinateDisplay(decimals = 2)
        assertEquals("+1.20 m", formatSignedLength(1.2, m, d))
        assertEquals("-0.40 m", formatSignedLength(-0.4, m, d))
        assertEquals("+0.00 m", formatSignedLength(-0.001, m, d))
    }

    @Test fun flatTargetsHaveNoHeight() {
        assertNull(targetHeight(12.5, drawingHasHeights = false))
        assertNull(targetHeight(0.0, drawingHasHeights = true))
        assertNull(targetHeight(null, drawingHasHeights = true))
        assertEquals(12.5, targetHeight(12.5, drawingHasHeights = true)!!, 0.0)
    }
}
