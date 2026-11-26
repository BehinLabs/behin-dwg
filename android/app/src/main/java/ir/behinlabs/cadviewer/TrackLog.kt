package ir.behinlabs.cadviewer

import android.util.Log
import java.io.File
import java.io.IOException
import java.util.Locale

/** One fix of a recorded track: where it was (WGS 84, and on the drawing when it is placed) and when. */
data class TrackPoint(
    val timeMillis: Long,
    val lat: Double,
    val lon: Double,
    val z: Double?,
    val x: Double?,
    val y: Double?,
)

/** A fix joins the track at most this often (a second of standing still adds nothing). */
internal const val TRACK_MIN_MS = 5_000L

/** A fix joins the track when it moved this far (metres), whatever the time. */
internal const val TRACK_MIN_M = 2.0

/**
 * Whether a fix extends the track: the first one always; later ones when the
 * device moved [TRACK_MIN_M] (metres, from the degrees at that latitude) or
 * stood still long enough that time passed ([TRACK_MIN_MS]).
 */
internal fun trackWantsPoint(last: TrackPoint?, lat: Double, lon: Double, timeMillis: Long): Boolean {
    if (last == null) return true
    if (timeMillis - last.timeMillis >= TRACK_MIN_MS) return true
    val dLat = (lat - last.lat) * 111_320.0
    val dLon = (lon - last.lon) * 111_320.0 * Math.cos(Math.toRadians((lat + last.lat) / 2.0))
    return Math.hypot(dLat, dLon) >= TRACK_MIN_M
}

internal const val TRACK_CSV_HEADER = "Time,Latitude,Longitude,Elevation,X,Y"

internal fun trackCsvRow(p: TrackPoint): String {
    fun n(v: Double?, d: Int) = v?.let { String.format(Locale.US, "%.${d}f", it) }.orEmpty()
    return listOf(isoUtc(p.timeMillis), n(p.lat, 9), n(p.lon, 9), n(p.z, 4), n(p.x, 6), n(p.y, 6)).joinToString(",")
}

internal fun parseTrackRow(line: String): TrackPoint? {
    val f = csvFields(line)
    if (f.size < 6) return null
    return TrackPoint(
        timeMillis = parseIsoUtc(f[0]) ?: return null,
        lat = f[1].toDoubleOrNull() ?: return null,
        lon = f[2].toDoubleOrNull() ?: return null,
        z = f[3].toDoubleOrNull(),
        x = f[4].toDoubleOrNull(),
        y = f[5].toDoubleOrNull(),
    )
}

/** An XML attribute or text value's `<`, `&` and quotes escaped. */
internal fun xmlEscape(s: String): String =
    s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace("\"", "&quot;")

/** A track as GPX 1.1 that other tools open (`name` is the drawing's). */
internal fun gpxText(name: String, points: List<TrackPoint>): String {
    val b = StringBuilder()
    b.append("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n")
    b.append("<gpx version=\"1.1\" creator=\"Behin CAD Viewer\" xmlns=\"http://www.topografix.com/GPX/1/1\">\n")
    b.append(" <trk>\n  <name>").append(xmlEscape(name)).append("</name>\n")
    b.append("  <trkseg>\n")
    for (p in points) {
        b.append("   <trkpt lat=\"").append(String.format(Locale.US, "%.9f", p.lat))
            .append("\" lon=\"").append(String.format(Locale.US, "%.9f", p.lon)).append("\">\n")
        p.z?.let { b.append("    <ele>").append(String.format(Locale.US, "%.4f", it)).append("</ele>\n") }
        b.append("    <time>").append(isoUtc(p.timeMillis)).append("</time>\n")
        b.append("   </trkpt>\n")
    }
    b.append("  </trkseg>\n </trk>\n</gpx>\n")
    return b.toString()
}

/** A drawing's recorded track, one CSV per drawing beside the recorded points'. */
class TrackLog(private val dir: File) {
    fun fileFor(drawing: DrawingKey) = File(dir, pointFileName(drawing).replace("-points.csv", "-track.csv"))

    /** The track recorded for `drawing` so far (empty when none or unreadable). */
    @Synchronized
    fun load(drawing: DrawingKey): List<TrackPoint> {
        val f = fileFor(drawing)
        if (!f.isFile) return emptyList()
        return try {
            f.readLines().drop(1).mapNotNull { line ->
                parseTrackRow(line).also { if (it == null && line.isNotBlank()) Log.w(MainActivity.TAG, "${f.name}: line not read: $line") }
            }
        } catch (e: IOException) {
            Log.w(MainActivity.TAG, "${f.name} not read", e)
            emptyList()
        }
    }

    /** Replaces the drawing's track with [points] (an empty list clears it). */
    @Synchronized
    fun save(drawing: DrawingKey, points: List<TrackPoint>): File {
        if (!dir.isDirectory && !dir.mkdirs()) throw IOException("cannot make $dir")
        val f = fileFor(drawing)
        val text = TRACK_CSV_HEADER + "\n" + points.joinToString("\n") { trackCsvRow(it) } + if (points.isEmpty()) "" else "\n"
        keep(f, text.toByteArray(Charsets.UTF_8))
        return f
    }

    /** Adds a point (the header first, for a new file); throws when it cannot write. */
    @Synchronized
    fun append(drawing: DrawingKey, p: TrackPoint): File {
        if (!dir.isDirectory && !dir.mkdirs()) throw IOException("cannot make $dir")
        val f = fileFor(drawing)
        val header = if (f.length() == 0L) TRACK_CSV_HEADER + "\n" else ""
        f.appendText(header + trackCsvRow(p) + "\n")
        return f
    }
}
