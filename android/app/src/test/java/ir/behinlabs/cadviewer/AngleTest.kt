package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class AngleTest {
    private val o = 0.0 to 0.0

    @Test fun aRightAngle() = assertEquals(90.0, vertexAngle(1.0 to 0.0, o, 0.0 to 5.0)!!, 1e-9)

    @Test fun theAngleIsTheSameEitherWayRound() {
        val a = 3.0 to 1.0
        val b = -2.0 to 4.0
        assertEquals(vertexAngle(a, o, b)!!, vertexAngle(b, o, a)!!, 1e-12)
    }

    @Test fun aStraightLineIs180AndFoldedBackIs0() {
        assertEquals(180.0, vertexAngle(-1.0 to 0.0, o, 2.0 to 0.0)!!, 1e-9)
        assertEquals(0.0, vertexAngle(1.0 to 1.0, o, 2.0 to 2.0)!!, 1e-9)
    }

    @Test fun anArmWithoutLengthHasNoAngle() {
        assertNull(vertexAngle(o, o, 1.0 to 1.0))
        assertNull(vertexAngle(1.0 to 1.0, o, o))
    }

    @Test fun bigCoordinatesKeepTheirPrecision() {
        val v = 5_000_000.123 to 4_000_000.456
        assertEquals(45.0, vertexAngle(v.first + 1 to v.second, v, v.first + 1 to v.second + 1)!!, 1e-6)
    }

    @Test fun anAngleIsWrittenInDegreesMinutesSeconds() {
        assertEquals("45°30'15\"", formatAngle(45.504166666))
        assertEquals("0°00'00\"", formatAngle(0.0))
        assertEquals("180°00'00\"", formatAngle(180.0))
    }
}
