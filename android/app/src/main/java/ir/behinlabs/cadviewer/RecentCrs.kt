package ir.behinlabs.cadviewer

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import uniffi.dwg_android.resolveCrs

/** How many coordinate systems the geo sheet remembers. */
internal const val RECENT_CRS_MAX = 8

/** Text → the coordinate system it names, canonical (`EPSG:n` or a PROJ string); null if none. */
internal typealias CrsResolver = (String) -> String?

/** The native [resolveCrs], with a failure logged and taken as "none". */
internal fun resolveCrsOrNull(text: String): String? =
    runCatching { resolveCrs(text) }
        .onFailure { Log.w("DwgViewer", "coordinate system '$text' not resolved", it) }
        .getOrNull()

/**
 * [recent] as the coordinate systems they name: each resolved, the ones that
 * name none dropped, and one kept per system (`32639`, `epsg:32639` and
 * `UTM84-39N` are all `EPSG:32639`), first wins.
 */
internal fun distinctCrs(recent: List<String>, resolve: CrsResolver, max: Int = RECENT_CRS_MAX): List<String> =
    recent.asSequence().mapNotNull { resolve(it.trim()) }.distinct().take(max).toList()

/**
 * The system [crs] names moved to the front of [recent] (canonical, see
 * [distinctCrs]), at most [max] kept. Text that names none leaves the list.
 */
internal fun withRecentCrs(
    recent: List<String>,
    crs: String,
    resolve: CrsResolver,
    max: Int = RECENT_CRS_MAX,
): List<String> {
    val c = crs.trim().takeIf { it.isNotEmpty() }?.let(resolve) ?: return recent
    return (listOf(c) + recent.filterNot { it == c }).take(max)
}

/** Keeps the recently applied coordinate systems (all drawings share them) in the app's preferences. */
class RecentCrsStore(context: Context) {
    private val prefs: SharedPreferences = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    /** Raw: run through [distinctCrs] before use (older entries may be uncanonical). */
    fun load(): List<String> = runCatching {
        prefs.getString(KEY, null).orEmpty().split('\n').map { it.trim() }.filter { it.isNotEmpty() }
    }.getOrElse {
        Log.w("DwgViewer", "recent coordinate systems unreadable; starting empty", it)
        emptyList()
    }

    /** Entries are single-line (a text field's), so a newline separates them. */
    fun save(recent: List<String>) {
        prefs.edit().putString(KEY, recent.joinToString("\n") { it.replace('\n', ' ') }).apply()
    }

    private companion object {
        const val FILE = "recent_crs"
        const val KEY = "list"
    }
}
