package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import kotlin.math.cos
import kotlin.math.sin
import uniffi.dwg_android.ScreenView

class PointCoordinatesTest {
    @Test fun recoversDrawingCoordinatesAcrossViewAngles() {
        for (az in listOf(0.0, 45.0, 90.0, -135.0)) {
            for (el in listOf(90.0, 35.264, -45.0)) {
                val a = Math.toRadians(az)
                val e = Math.toRadians(el)
                val x = 123456.25
                val y = -98765.5
                val px = cos(a) * x + sin(a) * y
                val py = -sin(a) * sin(e) * x + cos(a) * sin(e) * y
                val actual = drawingXY(px, py, az, el)!!
                assertEquals(x, actual.first, 1e-8)
                assertEquals(y, actual.second, 1e-8)
            }
        }
    }
    @Test fun snappedPixelsInvertNavigationIncludingRotation() {
        for (rotation in listOf(0.0, 0.7, -1.4)) {
            val view = ScreenView(300.0, -450.0, 2.5, rotation)
            val screen = Screen(view, 800, 600)
            val pixelX = 610.0
            val pixelY = 190.0
            val dx = (pixelX - 400.0) * view.unitsPerPixel
            val dy = (300.0 - pixelY) * view.unitsPerPixel
            val x = view.centerX + cos(rotation) * dx + sin(rotation) * dy
            val y = view.centerY - sin(rotation) * dx + cos(rotation) * dy
            val snap = screen.idPointSnap(x, y, 0.0, 90.0)
            assertEquals(pixelX, snap.x.toDouble(), 0.0001)
            assertEquals(pixelY, snap.y.toDouble(), 0.0001)
            assertEquals(x, snap.coordinate!!.first, 1e-8)
            assertEquals(y, snap.coordinate.second, 1e-8)
        }
    }

    @Test fun gpuOffsetAffectsCoordinatesWithoutMovingTheSnappedTip() {
        val screen = Screen(ScreenView(10.0, 20.0, 0.5, 0.0), 800, 600)
        val snap = screen.idPointSnap(10.0, 20.0, 0.0, 90.0, 123456.0, -98765.0)
        assertEquals(400f, snap.x, 0f)
        assertEquals(300f, snap.y, 0f)
        assertEquals(123466.0, snap.coordinate!!.first, 1e-8)
        assertEquals(-98745.0, snap.coordinate.second, 1e-8)
    }

    /** A snapped 3D end read the point on Z=0 under it instead of its own XY. */
    @Test fun aKnownWorldPointWinsOverThePlane() {
        val screen = Screen(ScreenView(0.0, 0.0, 1.0, 0.0), 800, 600)
        val snap = screen.idPointSnap(10.0, 20.0, 45.0, 35.264, world = Triple(0.0, 0.0, 100.0))
        assertEquals(0.0, snap.coordinate!!.first, 0.0)
        assertEquals(0.0, snap.coordinate.second, 0.0)
        assertEquals(100.0, snap.z!!, 0.0)
        assertEquals(410f, snap.x, 1e-4f)
        assertEquals(280f, snap.y, 1e-4f)
    }

    @Test fun withoutAWorldPointTheReadoutIsOnThePlane() {
        val screen = Screen(ScreenView(0.0, 0.0, 1.0, 0.0), 800, 600)
        val snap = screen.idPointSnap(10.0, 20.0, 0.0, 90.0)
        assertNull(snap.z)
        assertEquals(10.0, snap.coordinate!!.first, 1e-9)
    }

    @Test fun edgeOnHasNoUniquePointOnThePlane() {
        assertNull(drawingXY(10.0, 20.0, 45.0, 0.0))
    }

    @Test fun viewPointsInvertDrawingPoints() {
        for ((az, el) in listOf(0.0 to 90.0, 30.0 to 90.0, 225.0 to 35.264, -40.0 to 60.0)) {
            val v = viewXY(123.4, -56.7, az, el)!!
            val back = drawingXY(v.first, v.second, az, el)!!
            assertEquals(123.4, back.first, 1e-9)
            assertEquals(-56.7, back.second, 1e-9)
        }
        // A plan from the top is the drawing itself.
        assertEquals(10.0 to 20.0, viewXY(10.0, 20.0, 0.0, 90.0)!!.let { Math.round(it.first * 1e9) / 1e9 to Math.round(it.second * 1e9) / 1e9 })
        org.junit.Assert.assertNull(viewXY(1.0, 1.0, 0.0, 0.0))
    }
}
