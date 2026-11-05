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
data class RecentFile(
    val name: String,
    val uri: String,
    val favorite: Boolean = false,
    /** When it was last opened (epoch milliseconds); 0 if not known. */
    val openedAt: Long = 0,
    /** Its size in bytes; 0 if not known. */
    val size: Long = 0,
    /**
     * Listed under Recent. A favorite taken off Recent stays (false) so it
     * keeps its star; opening it again lists it again.
     */
    val inRecent: Boolean = true,
)

/**
 * [recent] with the drawing [name] at [uri], [size] bytes and opened at [openedAt], moved to the front (its star kept).
 * Only the non-favorites are capped at [max]: a favorite never falls off.
 */
internal fun withRecentFile(
    recent: List<RecentFile>,
    name: String,
    uri: String,
    openedAt: Long = 0,
    size: Long = 0,
    max: Int = RECENT_FILES_MAX,
): List<RecentFile> {
    val kept = recent.firstOrNull { it.uri == uri }?.favorite ?: false
    val next = listOf(RecentFile(name, uri, kept, openedAt, size, inRecent = true)) + recent.filterNot { it.uri == uri }
    return capRecent(next, max)
}

/**
 * [recent] with the star of the drawing at [uri] flipped (unknown: unchanged).
 * Unstarring a drawing that is no longer under Recent drops it: nothing lists it then.
 */
internal fun toggledFavorite(recent: List<RecentFile>, uri: String, max: Int = RECENT_FILES_MAX): List<RecentFile> =
    capRecent(
        recent.mapNotNull {
            when {
                it.uri != uri -> it
                it.favorite && !it.inRecent -> null
                else -> it.copy(favorite = !it.favorite)
            }
        },
        max,
    )

/**
 * [recent] with the drawing at [uri] taken off Recent: a favorite stays
 * among the favorites; any other drawing is dropped.
 */
internal fun withoutRecentFile(recent: List<RecentFile>, uri: String): List<RecentFile> =
    recent.mapNotNull {
        when {
            it.uri != uri -> it
            it.favorite -> it.copy(inRecent = false)
            else -> null
        }
    }

/** Every favorite, and the newest [max] others; the order kept. */
private fun capRecent(recent: List<RecentFile>, max: Int): List<RecentFile> {
    var others = 0
    return recent.filter { it.favorite || ++others <= max }
}

/** The drawings listed under Recent, newest first. */
internal fun recentOf(recent: List<RecentFile>): List<RecentFile> = recent.filter { it.inRecent }

/** The starred drawings, in the order they were opened. */
internal fun favoritesOf(recent: List<RecentFile>): List<RecentFile> = recent.filter { it.favorite }

/**
 * Text ⇄ list, so the store and its tests agree: a line per drawing,
 * `star<TAB>uri<TAB>openedAt<TAB>size<TAB>name`. The star is `0` (recent
 * only), `1` (a favorite, also recent) or `2` (a favorite taken off Recent),
 * so lists written before `2` existed read unchanged.
 */
internal fun encodeRecent(recent: List<RecentFile>): String =
    recent.joinToString("\n") {
        val star = when {
            !it.favorite -> "0"
            it.inRecent -> "1"
            else -> "2"
        }
        listOf(star, flat(it.uri), it.openedAt, it.size, flat(it.name)).joinToString("\t")
    }

/** Unreadable lines and repeated drawings are dropped; the older `star, uri, name` lines still read. */
internal fun decodeRecent(text: String): List<RecentFile> =
    text.lineSequence().mapNotNull { line ->
        val parts = line.split('\t')
        if (parts.size < 3 || parts[1].isEmpty()) return@mapNotNull null
        val (opened, size) = if (parts.size >= 5) {
            (parts[2].toLongOrNull() ?: 0L) to (parts[3].toLongOrNull() ?: 0L)
        } else {
            0L to 0L
        }
        val name = if (parts.size >= 5) parts[4] else parts[2]
        RecentFile(
            name.ifEmpty { "drawing" },
            parts[1],
            favorite = parts[0] == "1" || parts[0] == "2",
            openedAt = opened.coerceAtLeast(0),
            size = size.coerceAtLeast(0),
            inRecent = parts[0] != "2",
        )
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
