package ir.behinlabs.cadviewer

import android.content.Context
import android.content.SharedPreferences
import android.util.Log

/** Whether the interface and the drawing follow the system's light or dark setting. */
enum class ThemeMode { System, Light, Dark }

/** Where the position's fixes come from. */
enum class GnssSource {
    /** The device's own location (the fused provider, or GPS and the network). */
    Device,

    /** An external receiver over Bluetooth, sending NMEA sentences. */
    Bluetooth,
}

/** Where the interface's colours come from. */
enum class ColorSource {
    /** The wallpaper's Material You colours (Android 12+). */
    System,

    /** One of the presets in [SeedPalette.presets]. */
    Preset,

    /** A colour the user composed. */
    Custom,
}

/** What the user chose in Settings. Immutable: change it with `copy`. */
data class AppSettings(
    val themeMode: ThemeMode = ThemeMode.System,
    val colorSource: ColorSource = ColorSource.System,
    /** ARGB of the colour the scheme is built from (presets and custom). */
    val seed: Int = SeedPalette.presets.first().argb,
    val gpu: Boolean = true,
    /** How coordinates and lengths are written (ID Point, measure). */
    val coordinates: CoordinateDisplay = CoordinateDisplay(),
    /** [SnapMode] bits that Measure and the ID Point snap to. */
    val snapModes: Int = SnapMode.defaults,
    /** The map under the drawing: its source and opacity. */
    val basemap: BasemapPrefs = BasemapPrefs(),
    /** Where the position's fixes come from (an external receiver's address and name, when Bluetooth). */
    val gnss: GnssSource = GnssSource.Device,
    val gnssAddress: String = "",
    val gnssName: String = "",
) {
    /** The light/dark choice as the activity keeps it: null follows the system. */
    val darkOverride: Boolean?
        get() = when (themeMode) {
            ThemeMode.System -> null
            ThemeMode.Light -> false
            ThemeMode.Dark -> true
        }
}

/** Reads and writes [AppSettings] in the app's private preferences. */
class SettingsStore(context: Context) {
    private val prefs: SharedPreferences = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun load(): AppSettings {
        val d = AppSettings()
        return AppSettings(
            themeMode = prefs.enum(THEME, d.themeMode),
            colorSource = prefs.enum(SOURCE, d.colorSource),
            seed = prefs.getInt(SEED, d.seed),
            gpu = prefs.getBoolean(GPU, d.gpu),
            coordinates = loadCoordinates(d.coordinates),
            snapModes = prefs.getInt(SNAPS, d.snapModes) and SnapMode.entries.toSet().toMask(),
            basemap = BasemapPrefs(
                provider = prefs.enum(MAP_PROVIDER, d.basemap.provider),
                customTemplate = prefs.getString(MAP_URL, null).orEmpty(),
                mbtilesName = prefs.getString(MAP_MBTILES, null).orEmpty(),
                opacity = prefs.getFloat(MAP_OPACITY, d.basemap.opacity),
            ),
            gnss = prefs.enum(GNSS, d.gnss),
            gnssAddress = prefs.getString(GNSS_ADDRESS, null).orEmpty(),
            gnssName = prefs.getString(GNSS_NAME, null).orEmpty(),
        )
    }

    private fun loadCoordinates(d: CoordinateDisplay) = CoordinateDisplay(
        order = prefs.enum(ORDER, d.order),
        decimals = prefs.getInt(DECIMALS, d.decimals).let { n ->
            n.takeIf { it in 0..CoordinateDisplay.MAX_DECIMALS } ?: d.decimals.also {
                Log.w("DwgViewer", "decimals $n out of range; using $it")
            }
        },
        unit = prefs.enum(UNIT, d.unit),
        latLon = prefs.enum(LAT_LON, d.latLon),
        showLatLon = prefs.getBoolean(SHOW_LAT_LON, d.showLatLon),
        direction = prefs.enum(DIRECTION, d.direction),
    )

    fun save(s: AppSettings) {
        prefs.edit()
            .putString(THEME, s.themeMode.name)
            .putString(SOURCE, s.colorSource.name)
            .putInt(SEED, s.seed)
            .putBoolean(GPU, s.gpu)
            .putString(ORDER, s.coordinates.order.name)
            .putInt(DECIMALS, s.coordinates.decimals)
            .putString(UNIT, s.coordinates.unit.name)
            .putString(LAT_LON, s.coordinates.latLon.name)
            .putBoolean(SHOW_LAT_LON, s.coordinates.showLatLon)
            .putString(DIRECTION, s.coordinates.direction.name)
            .putInt(SNAPS, s.snapModes)
            .putString(MAP_PROVIDER, s.basemap.provider.name)
            .putString(MAP_URL, s.basemap.customTemplate)
            .putString(MAP_MBTILES, s.basemap.mbtilesName)
            .putFloat(MAP_OPACITY, s.basemap.opacity)
            .putString(GNSS, s.gnss.name)
            .putString(GNSS_ADDRESS, s.gnssAddress)
            .putString(GNSS_NAME, s.gnssName)
            .apply()
    }

    private inline fun <reified E : Enum<E>> SharedPreferences.enum(key: String, default: E): E {
        val name = getString(key, null) ?: return default
        return enumValues<E>().firstOrNull { it.name == name } ?: default.also {
            Log.w("DwgViewer", "unknown value '$name' for setting $key; using ${it.name}")
        }
    }

    private companion object {
        const val FILE = "settings"
        const val THEME = "theme_mode"
        const val SOURCE = "color_source"
        const val SEED = "seed"
        const val GPU = "gpu"
        const val ORDER = "coord_order"
        const val DECIMALS = "coord_decimals"
        const val UNIT = "coord_unit"
        const val LAT_LON = "coord_lat_lon"
        const val SHOW_LAT_LON = "coord_show_lat_lon"
        const val DIRECTION = "coord_direction"
        const val SNAPS = "snap_modes"
        const val MAP_PROVIDER = "map_provider"
        const val MAP_URL = "map_url"
        const val MAP_MBTILES = "map_mbtiles"
        const val MAP_OPACITY = "map_opacity"
        const val GNSS = "gnss_source"
        const val GNSS_ADDRESS = "gnss_address"
        const val GNSS_NAME = "gnss_name"
    }
}
