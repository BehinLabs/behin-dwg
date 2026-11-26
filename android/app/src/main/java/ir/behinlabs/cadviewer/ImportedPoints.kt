package ir.behinlabs.cadviewer

import android.util.Log
import java.io.File
import java.io.IOException
import java.util.Locale
import javax.xml.parsers.DocumentBuilderFactory
import org.w3c.dom.Element

/**
 * A point of an imported file (CSV, GPX or KML), before the drawing's
 * placement turns it into drawing coordinates: grid northing / easting
 * (PNEZD-style CSVs), or WGS 84 latitude / longitude (GPX, KML, lat/lon
 * CSVs), with whatever the file says besides.
 */
data class RawPoint(
    val number: String,
    val code: String,
    val z: Double?,
    val north: Double? = null,
    val east: Double? = null,
    val lat: Double? = null,
    val lon: Double? = null,
)

/** The points of a file, and whether their place is longitude / latitude. */
data class ImportedFile(val points: List<RawPoint>, val geodetic: Boolean)

/**
 * An imported point placed on the drawing: drawing coordinates (the grid's
 * when nothing places the drawing) and where it came from.
 */
data class ImportedPoint(
    val number: String,
    val code: String,
    val z: Double?,
    val x: Double,
    val y: Double,
    val lat: Double?,
    val lon: Double?,
)

/** Reads a points file: GPX or KML by its root element, anything else as CSV. */
internal fun parseImportedPoints(text: String): ImportedFile? {
    val t = text.trimStart('\uFEFF').trim()
    return when {
        t.startsWith("<") && t.contains("<gpx", ignoreCase = true) -> parseGpx(t)
        t.startsWith("<") && t.contains("<kml", ignoreCase = true) -> parseKml(t)
        else -> parseImportedCsv(t)
    }?.takeIf { it.points.isNotEmpty() }
}

/** The delimiter a CSV line most likely uses: the most frequent of comma, semicolon and tab. */
internal fun sniffDelimiter(line: String): Char =
    listOf(',', ';', '\t').maxBy { line.count { c -> c == it } }

/**
 * A surveyor's points CSV: a header row (Point, North, East, ...) when the
 * first line has words, else the classic PNEZD order. Lat/lon columns are
 * taken when the header names them.
 */
internal fun parseImportedCsv(text: String): ImportedFile? {
    val lines = text.trimStart('\uFEFF').lineSequence().filter { it.isNotBlank() }.toList()
    if (lines.isEmpty()) return null
    val delimiter = lines.map { sniffDelimiter(it) }.groupingBy { it }.eachCount().maxByOrNull { it.value }?.key ?: ','
    val fields = lines.map { splitCsvLine(it, delimiter) }
    // A header has words where the coordinates sit; a PNEZD row's words sit
    // only in the description, so its first line is not a header.
    val first = fields.first()
    val coordWords = (1..3).any { first.getOrNull(it)?.isNotBlank() == true && first[it].replace(',', '.').toDoubleOrNull() == null }
    val header = coordWords && first.any { it.replace(',', '.').toDoubleOrNull() == null }
    val body = if (header) fields.drop(1) else fields
    val cols = if (header) csvColumns(fields.first()) else defaultCsvColumns(body.firstOrNull()?.size ?: 0)
    val out = body.mapNotNull { r ->
        fun num(i: Int?) = i?.let { r.getOrNull(it)?.replace(',', '.')?.toDoubleOrNull() }
        fun text(i: Int?) = i?.let { r.getOrNull(it)?.trim() }.orEmpty()
        val lat = num(cols.lat)
        val lon = num(cols.lon)
        when {
            lat != null && lon != null -> RawPoint(text(cols.number), text(cols.code), num(cols.z), lat = lat, lon = lon)
            else -> {
                val north = num(cols.north) ?: return@mapNotNull null
                val east = num(cols.east) ?: return@mapNotNull null
                RawPoint(text(cols.number), text(cols.code), num(cols.z), north = north, east = east)
            }
        }
    }
    return ImportedFile(out, geodetic = cols.lat != null).takeIf { it.points.isNotEmpty() }
}

/** One CSV line's fields, keeping quoted delimiters and trimming whitespace. */
internal fun splitCsvLine(line: String, delimiter: Char): List<String> =
    csvFields(line, delimiter).map { it.trim() }

/** Which CSV column holds what: found by the header's words, or PNEZD by default. */
private class CsvColumns(
    val number: Int?, val north: Int, val east: Int, val z: Int?, val code: Int?,
    val lat: Int?, val lon: Int?,
)

private fun csvColumns(header: List<String>): CsvColumns {
    val norm = header.map { it.trim().lowercase(Locale.US) }
    fun find(exact: Set<String>, prefixes: Set<String> = emptySet()): Int? =
        norm.indices.firstOrNull { norm[it] in exact }
            ?: norm.indices.firstOrNull { i -> prefixes.any { norm[i].startsWith(it) } }
    // A "y"/"x" header pair means north/east; "lat"/"lon" (or "latitude"/
    // "longitude") means degrees. Exact matches take precedence over prefixes so
    // "Name" or "Number" is never mistaken for "n" (north).
    val north = find(setOf("north", "northing", "n", "y"), setOf("north"))
        ?: find(setOf("lat", "latitude"), setOf("lat"))
    val east = find(setOf("east", "easting", "e", "x"), setOf("east"))
        ?: find(setOf("lon", "lng", "long", "longitude"), setOf("lon", "longitud"))
    val lat = find(setOf("lat", "latitude"), setOf("lat"))
        ?.takeIf { find(setOf("lon", "lng", "long", "longitude"), setOf("lon", "longitud")) != null }
    val lon = find(setOf("lon", "lng", "long", "longitude"), setOf("lon", "longitud"))
        ?.takeIf { lat != null }
    val number = find(setOf("point", "pt", "num", "number", "no", "name", "id", "p"), setOf("point", "name", "num"))
    val code = find(setOf("code", "desc", "description", "d", "comment", "note"), setOf("code", "desc", "comment"))
    return CsvColumns(
        number = if (number == north || number == east || number == lat || number == lon) null else number,
        north = north ?: 1,
        east = east ?: 2,
        z = find(setOf("z", "elev", "elevation", "height", "rl", "h", "alt", "altitude"), setOf("elev", "height", "alt")),
        code = code?.takeIf { it != number },
        lat = lat,
        lon = lon,
    )
}

/** Without a header: PNEZD when there are five or more columns, else N, E, [Z]. */
private fun defaultCsvColumns(count: Int) = if (count >= 5) {
    CsvColumns(number = 0, north = 1, east = 2, z = 3, code = 4, lat = null, lon = null)
} else {
    CsvColumns(number = null, north = 0, east = 1, z = if (count >= 3) 2 else null, code = null, lat = null, lon = null)
}

/** The waypoints of a GPX file (name, ele, desc / cmt). */
internal fun parseGpx(text: String): ImportedFile? {
    val doc = xml(text) ?: return null
    val out = mutableListOf<RawPoint>()
    val nodes = doc.getElementsByTagName("wpt")
    for (i in 0 until nodes.length) {
        val w = nodes.item(i) as? Element ?: continue
        val lat = w.getAttribute("lat").toDoubleOrNull() ?: continue
        val lon = w.getAttribute("lon").toDoubleOrNull() ?: continue
        fun tag(name: String) = w.childElements(name)?.textContent?.trim()
        val z = tag("ele")?.toDoubleOrNull()
        val number = tag("name").orEmpty()
        val code = tag("desc") ?: tag("cmt") ?: ""
        out += RawPoint(number, code, z, lat = lat, lon = lon)
    }
    return ImportedFile(out, geodetic = true).takeIf { out.isNotEmpty() }
}

/** The point placemarks of a KML file (name, description, lon,lat[,alt]). */
internal fun parseKml(text: String): ImportedFile? {
    val doc = xml(text) ?: return null
    val out = mutableListOf<RawPoint>()
    val nodes = doc.getElementsByTagName("Placemark")
    for (i in 0 until nodes.length) {
        val p = nodes.item(i) as? Element ?: continue
        val coords = p.childElements("Point")?.getElementsByTagName("coordinates")?.item(0)?.textContent?.trim() ?: continue
        val ll = coords.split(",").map { it.trim().toDoubleOrNull() }
        if (ll.size < 2 || ll[0] == null || ll[1] == null) continue
        fun tag(name: String) = p.childElements(name)?.textContent?.trim()
        out += RawPoint(tag("name").orEmpty(), tag("description") ?: "", ll.getOrNull(2), lat = ll[1], lon = ll[0])
    }
    return ImportedFile(out, geodetic = true).takeIf { out.isNotEmpty() }
}

/** Parses an XML document, namespaces ignored (GPX and KML are machine-written). */
private fun xml(text: String): org.w3c.dom.Document? = runCatching {
    DocumentBuilderFactory.newInstance().apply {
        isNamespaceAware = false
        isExpandEntityReferences = false
        // Optional Xerces features: Android's Harmony parser rejects unknown feature URLs.
        runCatching { setFeature(javax.xml.XMLConstants.FEATURE_SECURE_PROCESSING, true) }
        runCatching { setFeature("http://apache.org/xml/features/nonvalidating/load-external-dtd", false) }
        runCatching { setFeature("http://xml.org/sax/features/external-general-entities", false) }
    }.newDocumentBuilder().parse(text.byteInputStream())
}.onFailure { Log.w(MainActivity.TAG, "points file not read as xml", it) }.getOrNull()

/** The element's first child element [name], or null. */
private fun Element.childElements(name: String): Element? {
    val nodes = childNodes
    for (i in 0 until nodes.length) {
        val e = nodes.item(i) as? Element ?: continue
        if (e.localName == name || e.tagName.substringAfterLast(':') == name) return e
    }
    return null
}

/** The columns of an imported points file (a sibling of the recorded points'). */
internal const val IMPORTED_CSV_HEADER = "Point,Code,Elevation,X,Y,Latitude,Longitude"

internal fun importedCsvRow(p: ImportedPoint): String {
    fun n(v: Double?, d: Int = 6) = v?.let { String.format(Locale.US, "%.${d}f", it) }.orEmpty()
    return listOf(csvField(p.number), csvField(p.code), n(p.z), n(p.x), n(p.y), n(p.lat, 9), n(p.lon, 9)).joinToString(",")
}

internal fun parseImportedRow(line: String): ImportedPoint? {
    val f = csvFields(line)
    if (f.size < 7) return null
    return ImportedPoint(
        number = f[0],
        code = f[1],
        z = f[2].toDoubleOrNull(),
        x = f[3].toDoubleOrNull() ?: return null,
        y = f[4].toDoubleOrNull() ?: return null,
        lat = f[5].toDoubleOrNull(),
        lon = f[6].toDoubleOrNull(),
    )
}

/** A drawing's imported points, one CSV per drawing beside the recorded points'. */
class ImportedPointsLog(private val dir: File) {
    fun fileFor(drawing: DrawingKey) = File(dir, pointFileName(drawing).replace("-points.csv", "-imported.csv"))

    /** The points imported for `drawing` so far (empty when none or unreadable). */
    @Synchronized
    fun load(drawing: DrawingKey): List<ImportedPoint> {
        val f = fileFor(drawing)
        if (!f.isFile) return emptyList()
        return try {
            f.readLines().drop(1).mapNotNull { line ->
                parseImportedRow(line).also { if (it == null && line.isNotBlank()) Log.w(MainActivity.TAG, "${f.name}: line not read: $line") }
            }
        } catch (e: IOException) {
            Log.w(MainActivity.TAG, "${f.name} not read", e)
            emptyList()
        }
    }

    /** Replaces the drawing's imported points with [points]. */
    @Synchronized
    fun save(drawing: DrawingKey, points: List<ImportedPoint>): File {
        if (!dir.isDirectory && !dir.mkdirs()) throw IOException("cannot make $dir")
        val f = fileFor(drawing)
        val text = IMPORTED_CSV_HEADER + "\n" + points.joinToString("\n") { importedCsvRow(it) } + if (points.isEmpty()) "" else "\n"
        keep(f, text.toByteArray(Charsets.UTF_8))
        return f
    }
}
