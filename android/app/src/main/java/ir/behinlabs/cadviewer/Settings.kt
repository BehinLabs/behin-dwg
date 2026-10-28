package ir.behinlabs.cadviewer

import android.content.Context
import android.content.SharedPreferences
import android.util.Log

/** Whether the interface and the drawing follow the system's light or dark setting. */
enum class ThemeMode { System, Light, Dark }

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
        )
    }

    fun save(s: AppSettings) {
        prefs.edit()
            .putString(THEME, s.themeMode.name)
            .putString(SOURCE, s.colorSource.name)
            .putInt(SEED, s.seed)
            .putBoolean(GPU, s.gpu)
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
    }
}
