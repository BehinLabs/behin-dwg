package ir.behinlabs.cadviewer

import uniffi.dwg_android.PointColumns
import uniffi.dwg_android.PointCsvOptions

/** Which points a CSV export takes. */
enum class PointsScope { All, VisibleLayers, Selected }

/** The field separator of a point file. */
enum class Delimiter(val char: String) { Comma(","), Semicolon(";"), Tab("\t") }

/** What the points sheet asks to export: the choices the sheet remembers while it is open. */
data class PointsExport(
    val scope: PointsScope = PointsScope.All,
    val columns: PointColumns = PointColumns.PNEZD,
    val delimiter: Delimiter = Delimiter.Comma,
    val header: Boolean = true,
)

/**
 * The options the native writer takes: the display's decimals, and its unit
 * as a scale from drawing units (1 when the drawing's units or the display
 * unit are unknown, as everywhere else coordinates are shown).
 */
internal fun pointCsvOptions(e: PointsExport, units: DrawingUnits, display: CoordinateDisplay): PointCsvOptions =
    PointCsvOptions(
        columns = e.columns,
        delimiter = e.delimiter.char,
        decimals = display.decimals.toUInt(),
        scale = convertLength(1.0, units, display).first,
        header = e.header,
    )

/** The default file name of a drawing's points export (`site-points-export.csv`). */
internal fun pointsExportFileName(drawing: String): String =
    pointFileName(drawing).removeSuffix("-points.csv") + "-points-export.csv"
