package ir.behinlabs.cadviewer

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import uniffi.dwg_android.GeoInfo
import uniffi.dwg_android.GeorefSettings
import uniffi.dwg_android.Point

/** Units a unitless (or wrongly labelled) drawing can be said to be in: `INSUNITS` codes. */
enum class DrawingUnit(val code: Long, val metres: Double, val symbol: String) {
    Millimetre(4, 0.001, "mm"),
    Centimetre(5, 0.01, "cm"),
    Metre(6, 1.0, "m"),
    Kilometre(7, 1000.0, "km"),
    Inch(1, 0.0254, "in"),
    Foot(2, 0.3048, "ft"),
    UsFoot(21, 1200.0 / 3937.0, "US ft"),
    ;

    companion object {
        fun ofCode(code: Long): DrawingUnit? = entries.firstOrNull { it.code == code }
    }
}

/**
 * Where the user says one drawing is: its coordinate system (over the
 * drawing's own), its units (over `INSUNITS`), and a ground → grid scale
 * factor about a base point. Kept per drawing (by file name).
 */
data class DrawingGeo(
    /** An EPSG code, Autodesk name or PROJ string; null: the drawing's own. */
    val crs: String? = null,
    val unit: DrawingUnit? = null,
    val groundFactor: Double = 1.0,
    val baseX: Double = 0.0,
    val baseY: Double = 0.0,
) {
    /** What `Drawing.georef` takes. */
    fun toSettings(): GeorefSettings = GeorefSettings(
        crs = crs?.trim()?.takeIf { it.isNotEmpty() },
        unitMetres = unit?.metres,
        groundFactor = groundFactor,
        groundBase = Point(baseX, baseY),
    )
}

/** The drawing's units after the user's choice: what lengths are converted from. */
internal fun effectiveUnits(info: GeoInfo?, geo: DrawingGeo): DrawingUnits =
    geo.unit?.let { DrawingUnits(it.metres, it.symbol) }
        ?: DrawingUnits(info?.unitMetres, info?.unitName.orEmpty())

/** Reads and writes [DrawingGeo] per drawing in the app's private preferences. */
class DrawingGeoStore(context: Context) {
    private val prefs: SharedPreferences = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun load(name: String): DrawingGeo {
        val k = key(name)
        val d = DrawingGeo()
        return runCatching {
            DrawingGeo(
                crs = prefs.getString("$k|crs", null),
                unit = prefs.getLong("$k|unit", -1).takeIf { it >= 0 }?.let { DrawingUnit.ofCode(it) },
                groundFactor = prefs.getDouble("$k|factor", d.groundFactor),
                baseX = prefs.getDouble("$k|base_x", d.baseX),
                baseY = prefs.getDouble("$k|base_y", d.baseY),
            )
        }.getOrElse {
            Log.w("DwgViewer", "geo settings of '$name' unreadable; using defaults", it)
            d
        }
    }

    fun save(name: String, g: DrawingGeo) {
        val k = key(name)
        prefs.edit().apply {
            if (g.crs.isNullOrBlank()) remove("$k|crs") else putString("$k|crs", g.crs.trim())
            if (g.unit == null) remove("$k|unit") else putLong("$k|unit", g.unit.code)
            // Doubles as their bits: a float would lose a factor's ppm.
            putLong("$k|factor", g.groundFactor.toRawBits())
            putLong("$k|base_x", g.baseX.toRawBits())
            putLong("$k|base_y", g.baseY.toRawBits())
        }.apply()
    }

    private fun SharedPreferences.getDouble(key: String, default: Double): Double =
        if (contains(key)) Double.fromBits(getLong(key, default.toRawBits())) else default

    private companion object {
        const val FILE = "drawing_geo"

        /** The prefix of a drawing's keys: `<name>|crs`, `<name>|unit`… */
        fun key(name: String) = name
    }
}
