package ir.behinlabs.cadviewer

import android.util.Log
import java.io.File
import java.io.IOException
import java.util.Locale
import uniffi.dwg_android.SnapKind

/**
 * A measurement kept on the drawing: what it measured and its points, in the
 * plan view (drawing units). Its figures are worked out again as it draws,
 * so a change of placement or units reads true.
 */
data class SavedMeasure(
    val mode: MeasureMode,
    val points: List<MeasurePoint>,
)

/** A point's measure row: `mode;x1,y1,kind,z;x2,y2,kind,z;…`. */
internal fun savedMeasureRow(m: SavedMeasure): String =
    (listOf(m.mode.name) + m.points.map { p ->
        listOf(
            String.format(Locale.US, "%.6f", p.x),
            String.format(Locale.US, "%.6f", p.y),
            p.kind?.name.orEmpty(),
            p.z?.let { String.format(Locale.US, "%.6f", it) }.orEmpty(),
        ).joinToString(",")
    }).joinToString(";")

/** A row back as a measurement; null for a line that does not read. */
internal fun parseSavedMeasureRow(line: String): SavedMeasure? {
    val parts = line.split(';')
    if (parts.size < 2) return null
    val mode = when (parts[0]) {
        MeasureMode.Distance.name -> MeasureMode.Distance
        MeasureMode.Area.name -> MeasureMode.Area
        MeasureMode.Angle.name -> MeasureMode.Angle
        else -> return null
    }
    val points = parts.drop(1).map { pp ->
        val f = pp.split(',')
        if (f.size < 2) return null
        MeasurePoint(
            x = f[0].toDoubleOrNull() ?: return null,
            y = f[1].toDoubleOrNull() ?: return null,
            kind = f.getOrNull(2)?.takeIf { it.isNotEmpty() }?.let { runCatching { SnapKind.valueOf(it) }.getOrNull() },
            z = f.getOrNull(3)?.takeIf { it.isNotEmpty() }?.toDoubleOrNull(),
        )
    }
    val complete = when (mode) {
        MeasureMode.Distance -> points.size == 2
        MeasureMode.Area -> points.size >= 3
        MeasureMode.Angle -> points.size == 3
    }
    return SavedMeasure(mode, points).takeIf { complete }
}

/** A drawing's kept measurements, one CSV per drawing (the app's own `measures` folder). */
class MeasureStore(private val dir: File) {
    fun fileFor(drawing: DrawingKey) = File(dir, pointFileName(drawing).replace("-points.csv", "-measures.csv"))

    /** The measurements kept for `drawing` (empty when none or unreadable). */
    @Synchronized
    fun load(drawing: DrawingKey): List<SavedMeasure> {
        val f = fileFor(drawing)
        if (!f.isFile) return emptyList()
        return try {
            f.readLines().mapNotNull { line ->
                parseSavedMeasureRow(line).also { if (it == null && line.isNotBlank()) Log.w(MainActivity.TAG, "${f.name}: line not read: $line") }
            }
        } catch (e: IOException) {
            Log.w(MainActivity.TAG, "${f.name} not read", e)
            emptyList()
        }
    }

    /** Replaces the drawing's kept measurements. */
    @Synchronized
    fun save(drawing: DrawingKey, measures: List<SavedMeasure>): File {
        if (!dir.isDirectory && !dir.mkdirs()) throw IOException("cannot make $dir")
        val f = fileFor(drawing)
        val text = measures.joinToString("\n") { savedMeasureRow(it) } + if (measures.isEmpty()) "" else "\n"
        keep(f, text.toByteArray(Charsets.UTF_8))
        return f
    }
}
