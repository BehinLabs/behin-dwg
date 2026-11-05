package ir.behinlabs.cadviewer

import android.util.Log
import java.io.File
import java.io.IOException
import java.text.ParseException
import java.text.SimpleDateFormat
import java.util.TimeZone
import java.util.Locale

/**
 * A point recorded at the device's position: its number and code, where it
 * is on the drawing (drawing units; Z when the fix had a height), and the
 * fix it came from.
 */
data class RecordedPoint(
    val number: String,
    val code: String,
    val point: DrawingPoint,
    val lat: Double,
    val lon: Double,
    val accuracy: Double?,
    val timeMillis: Long,
)

/** The columns: PNEZD first (what survey software imports), then the fix. */
internal const val POINT_CSV_HEADER = "Point,Northing,Easting,Elevation,Code,Latitude,Longitude,Accuracy,Time"

/** ISO 8601 in UTC, to the second ("2026-11-05T10:15:30Z"); `java.time` needs API 26. */
private fun isoFormat() = SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss'Z'", Locale.US).apply { timeZone = TimeZone.getTimeZone("UTC") }

internal fun isoUtc(millis: Long): String = isoFormat().format(java.util.Date(millis))

internal fun parseIsoUtc(s: String): Long? = try {
    isoFormat().parse(s)?.time
} catch (e: ParseException) {
    null
}

/** A CSV field, quoted when it holds a comma, a quote or a line break. */
internal fun csvField(s: String): String =
    if (s.any { it == ',' || it == '"' || it == '\n' || it == '\r' }) "\"" + s.replace("\"", "\"\"") + "\"" else s

/** One line of [POINT_CSV_HEADER]'s columns. */
internal fun csvRow(p: RecordedPoint): String {
    fun n(v: Double, d: Int) = String.format(Locale.US, "%.${d}f", v)
    return listOf(
        csvField(p.number),
        n(p.point.y, 4),
        n(p.point.x, 4),
        p.point.z?.let { n(it, 4) }.orEmpty(),
        csvField(p.code),
        n(p.lat, 9),
        n(p.lon, 9),
        p.accuracy?.let { n(it, 2) }.orEmpty(),
        isoUtc(p.timeMillis),
    ).joinToString(",")
}

/** The fields of a CSV line (quotes undone); a line break inside quotes is not supported. */
internal fun csvFields(line: String): List<String> {
    val out = mutableListOf<String>()
    val f = StringBuilder()
    var quoted = false
    var i = 0
    while (i < line.length) {
        val c = line[i]
        when {
            quoted && c == '"' && line.getOrNull(i + 1) == '"' -> { f.append('"'); i++ }
            c == '"' -> quoted = !quoted
            c == ',' && !quoted -> { out += f.toString(); f.clear() }
            else -> f.append(c)
        }
        i++
    }
    out += f.toString()
    return out
}

/** A line written by [csvRow] back as a point; null for the header or a line that does not read. */
internal fun parseRow(line: String): RecordedPoint? {
    val f = csvFields(line)
    if (f.size < 9) return null
    val n = f[1].toDoubleOrNull() ?: return null
    val e = f[2].toDoubleOrNull() ?: return null
    return RecordedPoint(
        number = f[0],
        code = f[4],
        point = DrawingPoint(e, n, f[3].toDoubleOrNull()),
        lat = f[5].toDoubleOrNull() ?: return null,
        lon = f[6].toDoubleOrNull() ?: return null,
        accuracy = f[7].toDoubleOrNull(),
        timeMillis = parseIsoUtc(f[8]) ?: 0,
    )
}

/**
 * The number after the last one: a trailing run of digits counts up keeping
 * its width and prefix ("A009" → "A010"); none yet → "1".
 */
internal fun nextPointNumber(points: List<RecordedPoint>): String {
    val last = points.lastOrNull()?.number ?: return "1"
    val m = Regex("^(.*?)(\\d+)$").find(last) ?: return "$last-1"
    val (prefix, digits) = m.destructured
    val next = (digits.toBigInteger() + java.math.BigInteger.ONE).toString()
    return prefix + next.padStart(digits.length, '0')
}

/** A file name for a drawing's points: its name without the extension, kept to safe characters. */
internal fun pointFileName(drawing: String): String {
    val base = drawing.substringBeforeLast('.').ifBlank { "drawing" }
    return base.replace(Regex("[^\\p{L}\\p{N}._-]+"), "_") + "-points.csv"
}

/** A drawing's recorded points, one CSV per drawing in `dir` (the app's own `points` folder). */
class PointLog(private val dir: File) {
    fun fileFor(drawing: String) = File(dir, pointFileName(drawing))

    /** The points recorded for `drawing` so far (empty when none or unreadable). */
    fun load(drawing: String): List<RecordedPoint> {
        val f = fileFor(drawing)
        if (!f.isFile) return emptyList()
        return try {
            f.readLines().drop(1).mapNotNull { line ->
                parseRow(line).also { if (it == null && line.isNotBlank()) Log.w(MainActivity.TAG, "${f.name}: line not read: $line") }
            }
        } catch (e: IOException) {
            Log.w(MainActivity.TAG, "${f.name} not read", e)
            emptyList()
        }
    }

    /** Adds a point (the header first, for a new file); throws when it cannot write. */
    fun append(drawing: String, p: RecordedPoint): File {
        if (!dir.isDirectory && !dir.mkdirs()) throw IOException("cannot make $dir")
        val f = fileFor(drawing)
        val header = if (f.length() == 0L) POINT_CSV_HEADER + "\n" else ""
        f.appendText(header + csvRow(p) + "\n")
        return f
    }
}
