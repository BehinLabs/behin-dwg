package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.dwg_android.PointColumns
import uniffi.dwg_android.PointInfo

class PointsExportTest {
    private val metres = DrawingUnits(1.0, "m")

    @Test fun decimalsAndDelimiterFollowTheChoices() {
        val o = pointCsvOptions(
            PointsExport(delimiter = Delimiter.Semicolon, columns = PointColumns.PENZD, header = false),
            metres, CoordinateDisplay(decimals = 2),
        )
        assertEquals(";", o.delimiter)
        assertEquals(2u, o.decimals)
        assertEquals(PointColumns.PENZD, o.columns)
        assertTrue(!o.header)
    }

    @Test fun scaleConvertsDrawingUnitsToTheDisplayUnit() {
        val feet = pointCsvOptions(PointsExport(), metres, CoordinateDisplay(unit = LengthUnit.Foot))
        assertEquals(1.0 / 0.3048, feet.scale, 1e-12)
        // Unknown drawing units are written as they are.
        val unknown = pointCsvOptions(PointsExport(), DrawingUnits(null, ""), CoordinateDisplay(unit = LengthUnit.Foot))
        assertEquals(1.0, unknown.scale, 0.0)
        assertEquals(1.0, pointCsvOptions(PointsExport(), metres, CoordinateDisplay()).scale, 0.0)
    }

    @Test fun tabIsADelimiter() {
        assertEquals("\t", pointCsvOptions(PointsExport(delimiter = Delimiter.Tab), metres, CoordinateDisplay()).delimiter)
    }

    @Test fun fileNameKeepsTheDrawingsNameSafe() {
        assertEquals("my_site-points-export.csv", pointsExportFileName("my site.dwg"))
        assertEquals("drawing-points-export.csv", pointsExportFileName(""))
    }

    @Test fun resultKeysAreStringsAndSummariesFallBackToLayerOrBlock() {
        val p = PointInfo(1622825uL, 1.0, 2.0, null, "", "", "", "", "TREES")
        // A ULong key crashed the lazy list's saved state ("Type of the key is not supported").
        assertEquals("1622825", p.listKey())
        assertEquals("TREES", p.summary())
        assertEquals("A1  ·  MH", p.copy(number = "A1", code = "MH").summary())
        assertEquals("SVPT", p.copy(block = "SVPT").summary())
    }
}
