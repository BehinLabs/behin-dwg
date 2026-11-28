package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.dwg_android.SnapKind

class InverseTest {
    @Test fun azimuthIsClockwiseFromNorth() {
        assertEquals(0.0, inverse(0.0, 0.0, null, 0.0, 10.0, null).azimuth!!, 1e-12)
        assertEquals(90.0, inverse(0.0, 0.0, null, 10.0, 0.0, null).azimuth!!, 1e-12)
        assertEquals(180.0, inverse(0.0, 0.0, null, 0.0, -10.0, null).azimuth!!, 1e-12)
        assertEquals(225.0, inverse(0.0, 0.0, null, -1.0, -1.0, null).azimuth!!, 1e-12)
        assertNull(inverse(5.0, 5.0, null, 5.0, 5.0, null).azimuth)
    }

    @Test fun heightsGiveSlopeAndGrade() {
        val i = inverse(0.0, 0.0, 100.0, 30.0, 40.0, 105.0)
        assertEquals(50.0, i.horizontal, 1e-12)
        assertEquals(5.0, i.dZ!!, 1e-12)
        assertEquals(Math.sqrt(2525.0), i.slope!!, 1e-12)
        assertEquals(10.0, i.gradePercent!!, 1e-12)
        val flat = inverse(0.0, 0.0, null, 30.0, 40.0, 105.0)
        assertNull(flat.dZ)
        assertNull(flat.slope)
        // Straight up: no run, no grade.
        assertNull(inverse(1.0, 1.0, 0.0, 1.0, 1.0, 3.0).gradePercent)
    }

    @Test fun bearingsByQuadrant() {
        assertEquals("N 45°30'15\" E", formatBearing(45.0 + 30.0 / 60 + 15.0 / 3600))
        assertEquals("S 30°00'00\" E", formatBearing(150.0))
        assertEquals("S 60°00'00\" W", formatBearing(240.0))
        assertEquals("N 10°00'00\" W", formatBearing(350.0))
        assertEquals("N 0°00'00\" E", formatBearing(0.0))
    }

    @Test fun azimuthsRoundAndCarry() {
        assertEquals("045°30'15\"", formatAzimuth(45.504166667))
        // 359°59'59.6" rounds to 360°: written 000°00'00".
        assertEquals("000°00'00\"", formatAzimuth(360.0 - 0.4 / 3600))
        assertEquals("010°01'00\"", formatAzimuth(10.0 + 59.7 / 3600))
    }

    @Test fun polygonAreaFarFromTheOrigin() {
        val e0 = 512_345.0
        val n0 = 3_912_345.0
        val sq = listOf(e0 to n0, e0 + 10 to n0, e0 + 10 to n0 + 20, e0 to n0 + 20)
        val (a, p) = polygonAreaPerimeter(sq)
        assertEquals(200.0, a, 1e-9)
        assertEquals(60.0, p, 1e-9)
        // Either winding.
        assertEquals(200.0, polygonAreaPerimeter(sq.reversed()).first, 1e-9)
        assertEquals(0.0 to 0.0, polygonAreaPerimeter(listOf(1.0 to 1.0)))
    }

    @Test fun areaUnits() {
        val m = DrawingUnits(1.0, "m")
        assertEquals("12500.000 m²  ·  1.2500 ha", formatArea(12_500.0, m, CoordinateDisplay(unit = LengthUnit.Metre)))
        val ft = CoordinateDisplay(unit = LengthUnit.Foot, decimals = 1)
        assertEquals("43560.0 ft²  ·  1.0000 ac", formatArea(43_560.0, DrawingUnits(0.3048, "ft"), ft))
        assertEquals("3000000.000 mm²  ·  0.0003 ha", formatArea(3_000_000.0, DrawingUnits(0.001, "mm"), CoordinateDisplay()))
        assertEquals("7.000", formatArea(7.0, DrawingUnits(null, ""), CoordinateDisplay()))
    }

    @Test fun snapModeBitsFollowTheCore() {
        // behin_dwg_render::snap::modes: END 1, MID 2, CENTER 4, NODE 8, INSERT 16,
        // INTERSECTION 32, PERPENDICULAR 64, NEAREST 128; DEFAULT = 63.
        assertEquals(listOf(1, 2, 4, 8, 16, 32, 64, 128), SnapMode.entries.map { it.bit })
        assertEquals(63, SnapMode.defaults)
        assertEquals(setOf(SnapMode.End, SnapMode.Nearest), snapModesOf(SnapMode.End.bit or SnapMode.Nearest.bit))
        assertEquals(SnapMode.Center, SnapMode.of(SnapKind.CENTER))
    }

    @Test fun everyKindHasAGlyphInTheUnitBox() {
        for (k in SnapKind.entries) {
            val g = snapGlyph(k)
            assertTrue("$k", g.isNotEmpty())
            assertTrue("$k", g.all { s -> s.all { it in -1.0001f..1.0001f } })
        }
    }
}
