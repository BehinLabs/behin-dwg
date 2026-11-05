package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PositionTest {
    private fun fix(t: Long, acc: Double?, provider: String = "gps") = Fix(35.0, 51.0, accuracy = acc, timeMillis = t, provider = provider)

    @Test fun theFirstFixIsTaken() = assertTrue(preferFix(null, fix(0, 50.0)))

    @Test fun aRoughNetworkFixDoesNotReplaceAGoodGpsOne() {
        val gps = fix(1000, 3.0)
        assertFalse(preferFix(gps, fix(2000, 30.0, "network")))
        // The same source always moves on, however rough.
        assertTrue(preferFix(gps, fix(2000, 30.0)))
        // Any fix replaces a stale one.
        assertTrue(preferFix(gps, fix(1000 + FIX_STALE_MS + 1, 30.0, "network")))
        // A better one from elsewhere is taken.
        assertTrue(preferFix(gps, fix(2000, 2.0, "network")))
    }

    @Test fun anOlderFixIsDropped() = assertFalse(preferFix(fix(5000, 3.0), fix(4000, 1.0)))

    @Test fun debugFixesRead() {
        val f = parseDebugFix("31.37, 48.93,12.5,0.8", 42)!!
        assertEquals(31.37, f.lat, 0.0)
        assertEquals(48.93, f.lon, 0.0)
        assertEquals(12.5, f.height!!, 0.0)
        assertEquals(0.8, f.accuracy!!, 0.0)
        assertEquals(42L, f.timeMillis)
        assertNull(parseDebugFix("31.37,48.93", 0)!!.height)
        assertNull(parseDebugFix("91,0", 0))
        assertNull(parseDebugFix("1,2,3,4,5,6", 0))
        // A course walks: it is a heading without a compass.
        assertEquals(45.0, courseOf(parseDebugFix("1,2,3,4,45", 0)!!)!!, 0.0)
        assertNull(courseOf(f))
        assertNull(parseDebugFix("north,east", 0))
        assertNull(parseDebugFix("NaN,0", 0))
    }

    @Test fun compassReadingsSmoothTheShortWayRound() {
        assertEquals(350.0, smoothAngle(null, -10.0, 0.2), 1e-9)
        // From 350° to 10° is 20° clockwise, not 340° back.
        assertEquals(354.0, smoothAngle(350.0, 10.0, 0.2), 1e-9)
        assertEquals(6.0, smoothAngle(10.0, 350.0, 0.2), 1e-9)
    }

    @Test fun aCourseNeedsSpeed() {
        assertNull(courseOf(Fix(0.0, 0.0, bearing = 90.0, speed = 0.2)))
        assertEquals(90.0, courseOf(Fix(0.0, 0.0, bearing = 90.0, speed = 1.5))!!, 0.0)
        assertNull(courseOf(Fix(0.0, 0.0, speed = 3.0)))
    }

    @Test fun anglesCompareAcrossTheTurn() {
        assertEquals(-0.2, angleBetween(Math.PI - 0.1, -Math.PI + 0.1), 1e-9)
        assertEquals(0.5, angleBetween(0.5, 4 * Math.PI), 1e-9)
        assertEquals(170.0, norm180(-190.0), 1e-9)
        assertEquals(180.0, norm180(180.0), 1e-9)
    }
}
