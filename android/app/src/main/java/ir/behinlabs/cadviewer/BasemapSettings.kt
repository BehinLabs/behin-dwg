package ir.behinlabs.cadviewer

/** Where the map under the drawing comes from. */
enum class BasemapProvider { Osm, GoogleSatellite, GoogleHybrid, Mbtiles, Custom }

/** What the user chose for the map (kept in Settings; whether it is on is per session). */
data class BasemapPrefs(
    val provider: BasemapProvider = BasemapProvider.Osm,
    /** The tile URL of [BasemapProvider.Custom]: `{z}`, `{x}`, `{y}` and optionally `{s}`. */
    val customTemplate: String = "",
    /** The file name of [BasemapProvider.Mbtiles]'s archive, in the app's `mbtiles` folder. */
    val mbtilesName: String = "",
    /** How opaque the map is (0.1..1). */
    val opacity: Float = DEFAULT_OPACITY,
) {
    companion object {
        const val DEFAULT_OPACITY = 0.7f
        const val MIN_OPACITY = 0.1f
    }
}

/** An MBTiles archive's key in the tile cache and as the map's source. */
internal const val MBTILES_PREFIX = "mbtiles:"

/** OpenStreetMap's standard tiles (its usage policy applies; see [TileStore]). */
internal const val OSM_TEMPLATE = "https://tile.openstreetmap.org/{z}/{x}/{y}.png"

/**
 * Google's satellite (`s`) and hybrid (`y`: satellite with roads and labels)
 * tiles, from the same unofficial endpoint Google's own pages use. Google's
 * terms do not allow third-party apps to fetch them: a choice the user makes.
 */
internal const val GOOGLE_SATELLITE_TEMPLATE = "https://mt1.google.com/vt/lyrs=s&x={x}&y={y}&z={z}"
internal const val GOOGLE_HYBRID_TEMPLATE = "https://mt1.google.com/vt/lyrs=y&x={x}&y={y}&z={z}"

/** Whether a tile URL can be used: https, and naming the tile. A map is never fetched over plain http. */
internal fun validTemplate(t: String): Boolean {
    val s = t.trim()
    return s.startsWith("https://", ignoreCase = true) && s.length > "https://".length &&
        listOf("{z}", "{x}", "{y}").all { it in s } && s.none { it.isWhitespace() }
}

/** The template in use, or null when a custom one is chosen but not usable, or an archive is missing. */
internal fun BasemapPrefs.template(): String? = when (provider) {
    BasemapProvider.Osm -> OSM_TEMPLATE
    BasemapProvider.GoogleSatellite -> GOOGLE_SATELLITE_TEMPLATE
    BasemapProvider.GoogleHybrid -> GOOGLE_HYBRID_TEMPLATE
    BasemapProvider.Mbtiles -> mbtilesName.takeIf { it.isNotBlank() }?.let { MBTILES_PREFIX + it }
    BasemapProvider.Custom -> customTemplate.trim().takeIf(::validTemplate)
}

internal fun BasemapPrefs.coercedOpacity(): Float =
    if (opacity.isNaN()) BasemapPrefs.DEFAULT_OPACITY
    else opacity.coerceIn(BasemapPrefs.MIN_OPACITY, 1f)

/**
 * The drawing windows a screen shows, as the tiles' window: the drawing's
 * bounding box of the pixel corners (they may be turned or the view tilted).
 */
internal fun windowOf(corners: List<Pair<Double, Double>?>): uniffi.dwg_android.Window? {
    val c = corners.filterNotNull()
    if (c.size < corners.size || c.isEmpty()) return null
    return uniffi.dwg_android.Window(
        c.minOf { it.first }, c.minOf { it.second }, c.maxOf { it.first }, c.maxOf { it.second },
    )
}
