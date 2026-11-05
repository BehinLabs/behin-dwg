package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class PointLogTest {
    @get:Rule val tmp = TemporaryFolder()

    private val p = RecordedPoint(
        number = "A009",
        code = "kerb, \"top\"",
        point = DrawingPoint(538_123.45678, 3_950_456.7, 12.3),
        lat = 35.68901234,
        lon = 51.41234567,
        accuracy = 0.84,
        timeMillis = 1_793_000_000_000,
    )

    @Test fun rowsArePnezdThenTheFix() {
        assertEquals(
            "A009,3950456.7000,538123.4568,12.3000,\"kerb, \"\"top\"\"\",35.689012340,51.412345670,0.84,2026-10-26T07:33:20Z",
            csvRow(p),
        )
        assertEquals("Point,Northing,Easting,Elevation", POINT_CSV_HEADER.split(",").take(4).joinToString(","))
    }

    @Test fun rowsReadBack() {
        val back = parseRow(csvRow(p))!!
        assertEquals(p.number, back.number)
        assertEquals(p.code, back.code)
        assertEquals(538_123.4568, back.point.x, 1e-9)
        assertEquals(12.3, back.point.z!!, 1e-9)
        assertEquals(p.timeMillis, back.timeMillis)
        assertNull(parseRow(POINT_CSV_HEADER))
        assertNull(parseRow(csvRow(p.copy(point = DrawingPoint(1.0, 2.0))))!!.point.z)
    }

    @Test fun numbersCountOn() {
        assertEquals("1", nextPointNumber(emptyList()))
        assertEquals("A010", nextPointNumber(listOf(p)))
        assertEquals("100", nextPointNumber(listOf(p.copy(number = "99"))))
        assertEquals("CP-1", nextPointNumber(listOf(p.copy(number = "CP"))))
    }

    @Test fun fileNamesAreSafe() {
        assertEquals("site_plan_v2-points.csv", pointFileName("site plan/v2.dwg"))
        assertEquals("نقشه-points.csv", pointFileName("نقشه.dwg"))
        assertEquals("drawing-points.csv", pointFileName(".dwg"))
    }

    @Test fun theLogAppendsUnderOneHeader() {
        val log = PointLog(tmp.root.resolve("points"))
        log.append("a.dwg", p)
        val f = log.append("a.dwg", p.copy(number = "A010"))
        val lines = f.readLines()
        assertEquals(POINT_CSV_HEADER, lines[0])
        assertEquals(3, lines.size)
        assertEquals(listOf("A009", "A010"), log.load("a.dwg").map { it.number })
        assertEquals(emptyList<RecordedPoint>(), log.load("b.dwg"))
    }
}
