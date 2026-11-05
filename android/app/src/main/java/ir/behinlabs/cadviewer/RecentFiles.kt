package ir.behinlabs.cadviewer

import android.content.Context
import android.content.SharedPreferences
import android.util.Log

/** How many non-favorite drawings the welcome screen remembers. */
internal const val RECENT_FILES_MAX = 8

/**
 * A drawing opened from a document ([uri] is re-openable through the
 * persisted read grant), as the welcome screen lists it.
 */
data class RecentFile(val name: String, val uri: String, val favorite: Boolean = false)

/**
 * [recent] with the drawing [name] at [uri] moved to the front (its star kept).
 * Only the non-favorites are capped at [max]: a favorite never falls off.
 */
internal fun withRecentFile(
    recent: List<RecentFile>,
    name: String,
    uri: String,
    max: Int = RECENT_FILES_MAX,
): List<RecentFile> {
    val kept = recent.firstOrNull { it.uri == uri }?.favorite ?: false
    val next = listOf(RecentFile(name, uri, kept)) + recent.filterNot { it.uri == uri }
    return capRecent(next, max)
}

/** [recent] with the star of the drawing at [uri] flipped (unknown: unchanged). */
internal fun toggledFavorite(recent: List<RecentFile>, uri: String, max: Int = RECENT_FILES_MAX): List<RecentFile> =
    capRecent(recent.map { if (it.uri == uri) it.copy(favorite = !it.favorite) else it }, max)

/** [recent] without the drawing at [uri]. */
internal fun withoutRecentFile(recent: List<RecentFile>, uri: String): List<RecentFile> =
    recent.filterNot { it.uri == uri }

/** Every favorite, and the newest [max] others; the order kept. */
private fun capRecent(recent: List<RecentFile>, max: Int): List<RecentFile> {
    var others = 0
    return recent.filter { it.favorite || ++others <= max }
}

/** The favorites first, then the rest, each in the order they were opened. */
internal fun listedRecent(recent: List<RecentFile>): List<RecentFile> =
    recent.filter { it.favorite } + recent.filterNot { it.favorite }

/** Text ⇄ list, so the store and its tests agree: a line per drawing, `star<TAB>uri<TAB>name`. */
internal fun encodeRecent(recent: List<RecentFile>): String =
    recent.joinToString("\n") {
        listOf(if (it.favorite) "1" else "0", flat(it.uri), flat(it.name)).joinToString("\t")
    }

/** Unreadable lines and repeated drawings are dropped. */
internal fun decodeRecent(text: String): List<RecentFile> =
    text.lineSequence().mapNotNull { line ->
        val parts = line.split('\t', limit = 3)
        if (parts.size < 3 || parts[1].isEmpty()) return@mapNotNull null
        RecentFile(parts[2].ifEmpty { "drawing" }, parts[1], parts[0] == "1")
    }.distinctBy { it.uri }.toList()

private fun flat(text: String) = text.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ')

/** Keeps the recent and favorite drawings in the app's preferences. */
class RecentFilesStore(context: Context) {
    private val prefs: SharedPreferences = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun load(): List<RecentFile> = runCatching {
        prefs.getString(KEY, null)?.let(::decodeRecent).orEmpty()
    }.getOrElse {
        Log.w("DwgViewer", "recent files unreadable; starting empty", it)
        emptyList()
    }

    fun save(recent: List<RecentFile>) {
        prefs.edit().putString(KEY, encodeRecent(recent)).apply()
    }

    private companion object {
        const val FILE = "recent_files"
        const val KEY = "list"
    }
}
