package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class PointLogTest {
    @get:Rule val tmp = TemporaryFolder()

    private val p = RecordedPoint(
        number = "A009",
        code = "kerb, \"top\"",
        point = DrawingPoint(538_123.45678, 3_950_456.7, 12.3),
        grid = DrawingPoint(538_123.45678, 3_950_456.7, 12.3),
        lat = 35.68901234,
        lon = 51.41234567,
        accuracy = 0.84,
        timeMillis = 1_793_000_000_000,
    )

    @Test fun rowsArePnezdThenTheFix() {
        assertEquals(
            "A009,3950456.7000,538123.4568,12.3000,\"kerb, \"\"top\"\"\",35.689012340,51.412345670,0.84,2026-10-26T07:33:20Z," +
                "538123.456780,3950456.700000,12.300000",
            csvRow(p),
        )
        assertEquals("Point,Northing,Easting,Elevation", POINT_CSV_HEADER.split(",").take(4).joinToString(","))
    }

    @Test fun rowsReadBack() {
        val back = parseRow(csvRow(p))!!
        assertEquals(p.number, back.number)
        assertEquals(p.code, back.code)
        assertEquals(538_123.45678, back.point.x, 1e-9)
        assertEquals(12.3, back.point.z!!, 1e-9)
        assertEquals(p.timeMillis, back.timeMillis)
        assertNull(parseRow(POINT_CSV_HEADER))
        assertNull(parseRow(csvRow(p.copy(point = DrawingPoint(1.0, 2.0))))!!.point.z)
    }

    @Test fun aPlacedDrawingsPointIsWrittenOnTheGridAndReadBackOnTheDrawing() {
        // Local drawing coordinates, placed by a frame onto UTM: the file's
        // N/E are the grid's (what the ID Point shows), the drawing point is kept.
        val placed = p.copy(point = DrawingPoint(100.0, 200.0, 5.0), grid = DrawingPoint(538_000.0, 3_950_000.0, 5.0))
        val f = csvFields(csvRow(placed))
        assertEquals("3950000.0000", f[1])
        assertEquals("538000.0000", f[2])
        val back = parseRow(csvRow(placed))!!
        assertEquals(placed.point, back.point)
        assertEquals(placed.grid, back.grid)
    }

    @Test fun numbersCountOn() {
        assertEquals("1", nextPointNumber(emptyList()))
        assertEquals("A010", nextPointNumber(listOf(p)))
        assertEquals("100", nextPointNumber(listOf(p.copy(number = "99"))))
        assertEquals("CP-1", nextPointNumber(listOf(p.copy(number = "CP"))))
    }

    @Test fun fileNamesAreSafe() {
        val k = { name: String -> DrawingKey(name, "content://x/1") }
        val tag = k("a").tag
        assertEquals("site_plan_v2_dwg-$tag-points.csv", pointFileName(k("site plan/v2.dwg")))
        assertEquals("نقشه_dwg-$tag-points.csv", pointFileName(k("نقشه.dwg")))
        assertEquals("drawing_dwg-$tag-points.csv", pointFileName(k(".dwg")))
        assertEquals("plan-$tag-points.csv", pointFileName(k("plan")))
    }

    @Test fun drawingsOfOneNameKeepTheirOwnPoints() {
        // Same name, different folders; and the same name as DWG and DXF.
        val a = DrawingKey("plan.dwg", "content://docs/siteA%2Fplan.dwg")
        val b = DrawingKey("plan.dwg", "content://docs/siteB%2Fplan.dwg")
        val dxf = DrawingKey("plan.dxf", "content://docs/siteA%2Fplan.dxf")
        val names = listOf(a, b, dxf).map(::pointFileName)
        assertEquals(3, names.toSet().size)
        assertEquals(a.copy().tag, a.tag)
        val log = PointLog(tmp.root.resolve("points"))
        log.append(a, p)
        assertEquals(1, log.load(a).size)
        assertEquals(0, log.load(b).size)
        assertEquals(0, log.load(dxf).size)
        assertTrue(a.id != b.id && a.id != dxf.id)
    }

    @Test fun theLogAppendsUnderOneHeader() {
        val log = PointLog(tmp.root.resolve("points"))
        val key = DrawingKey("a.dwg", "/sdcard/a.dwg")
        log.append(key, p)
        val f = log.append(key, p.copy(number = "A010"))
        val lines = f.readLines()
        assertEquals(POINT_CSV_HEADER, lines[0])
        assertEquals(3, lines.size)
        assertEquals(listOf("A009", "A010"), log.load(key).map { it.number })
        assertEquals(emptyList<RecordedPoint>(), log.load(DrawingKey("b.dwg", "/sdcard/b.dwg")))
    }
}
