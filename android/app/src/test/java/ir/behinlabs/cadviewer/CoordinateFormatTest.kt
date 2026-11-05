package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class CoordinateFormatTest {
    private val metres = DrawingUnits(1.0, "m")
    private val unitless = DrawingUnits(null, "")
    private val usFeet = DrawingUnits(1200.0 / 3937.0, "US ft")

    @Test fun pointInDrawingUnitsEastFirst() {
        assertEquals(
            "E 512345.123   N 3912345.457   Z 12.300 m",
            formatPoint(512345.1234, 3912345.4567, 12.3, metres, CoordinateDisplay(), geographic = true),
        )
    }

    @Test fun northFirstAndFewerDecimals() {
        val d = CoordinateDisplay(order = AxisOrder.NorthEast, decimals = 1)
        assertEquals("N 20.0   E 10.0 m", formatPoint(10.0, 20.0, null, metres, d, geographic = true))
    }

    @Test fun localDrawingsSayXY() {
        assertEquals("X 1.000   Y 2.000", formatPoint(1.0, 2.0, null, unitless, CoordinateDisplay(), geographic = false))
    }

    @Test fun convertsBetweenMetresAndFeet() {
        val ft = CoordinateDisplay(unit = LengthUnit.Foot)
        assertEquals("3.281 ft", formatLength(1.0, metres, ft))
        val usft = CoordinateDisplay(unit = LengthUnit.UsFoot)
        assertEquals("1.000 US ft", formatLength(1.0, usFeet, usft))
        // International and US survey feet differ by 2 ppm: visible on big coordinates.
        assertEquals("2000004.000 ft", formatLength(2_000_000.0, usFeet, ft))
        val m = CoordinateDisplay(unit = LengthUnit.Metre, decimals = 4)
        assertEquals("0.3048 m", formatLength(1.0, DrawingUnits(0.3048, "ft"), m))
    }

    @Test fun unknownUnitsStayInDrawingUnits() {
        val m = CoordinateDisplay(unit = LengthUnit.Metre)
        assertEquals("1234.500", formatLength(1234.5, unitless, m))
    }

    @Test fun noNegativeZero() {
        assertEquals("0.000 m", formatLength(-0.0001, metres, CoordinateDisplay()))
    }

    @Test fun dmsWithHemispheres() {
        assertEquals("35°21'12.3456\"N", formatDms(35.353429333, 'N', 'S', 4))
        assertEquals("51°23'45.6789\"W", formatDms(-51.396021916, 'E', 'W', 4))
        assertEquals("0°00'00.0\"N", formatDms(0.0, 'N', 'S', 1))
        assertEquals("12°00'05\"E", formatDms(12.0 + 5.0 / 3600, 'E', 'W', 0))
    }

    @Test fun dmsRoundingCarriesIntoMinutesAndDegrees() {
        // 59.99996″ rounds to 60.0000″: the next minute, then the next degree.
        assertEquals("10°01'00.0000\"N", formatDms(10.0 + 59.99996 / 3600, 'N', 'S', 4))
        assertEquals("11°00'00.000\"N", formatDms(10.0 + 59.0 / 60 + 59.9996 / 3600, 'N', 'S', 3))
    }

    @Test fun latLonFollowsTheChosenFormat() {
        val dms = CoordinateDisplay()
        assertEquals("35°00'00.0000\"N  51°30'00.0000\"E", formatLatLon(51.5, 35.0, dms))
        val dec = CoordinateDisplay(latLon = LatLonFormat.Decimal)
        assertEquals("35.00000000°  -51.50000000°", formatLatLon(-51.5, 35.0, dec))
    }

    @Test fun gridIsNotConverted() {
        assertEquals("N 2.00   E 1.00", formatGrid(1.0, 2.0, CoordinateDisplay(order = AxisOrder.NorthEast, decimals = 2)))
    }

    @Test fun decimalsAreBounded() {
        assertThrows(IllegalArgumentException::class.java) { CoordinateDisplay(decimals = 7) }
        assertThrows(IllegalArgumentException::class.java) { formatDms(1.0, 'N', 'S', 9) }
    }

    @Test fun ltrIslandsWrapTheTextWhole() {
        assertEquals("\u2066" + "12.300 m" + "\u2069", ltr("12.300 m"))
    }
}
