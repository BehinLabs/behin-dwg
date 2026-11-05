package ir.behinlabs.cadviewer

import android.content.Context
import android.content.SharedPreferences
import android.net.Uri
import android.provider.DocumentsContract
import android.util.Log
import java.util.Locale

/**
 * A project folder: a folder the user picked (a document tree, [uri], read
 * through its persisted grant) whose drawings the start screen lists, as a
 * field crew keeps a job's drawings together.
 */
data class ProjectFolder(val name: String, val uri: String)

/** One thing in a folder: a subfolder or a drawing. [documentId] names it within the tree. */
data class FolderEntry(
    val name: String,
    val documentId: String,
    val isFolder: Boolean,
    /** Bytes; 0 if not known (or a folder). */
    val size: Long = 0,
    /** Last changed (epoch milliseconds); 0 if not known. */
    val modified: Long = 0,
)

/** The files the viewer opens. */
private val DRAWING_EXTENSIONS = setOf("dwg", "dxf")

internal fun isDrawingName(name: String): Boolean =
    name.substringAfterLast('.', "").lowercase(Locale.ROOT) in DRAWING_EXTENSIONS

/**
 * What a folder's listing shows: subfolders, then drawings, each in natural
 * order; hidden entries (`.git`, `.thumbnails`) and other files left out.
 * [query] keeps only names that hold it (any case); a search keeps folders
 * out, as they cannot match a drawing's name below them.
 */
internal fun folderListing(entries: List<FolderEntry>, query: String = ""): List<FolderEntry> {
    val q = query.trim()
    return entries.asSequence()
        .filter { !it.name.startsWith('.') }
        .filter { it.isFolder || isDrawingName(it.name) }
        .filter { q.isEmpty() || (!it.isFolder && it.name.contains(q, ignoreCase = true)) }
        .sortedWith(compareBy<FolderEntry> { !it.isFolder }.thenBy(NaturalOrder) { it.name })
        .toList()
}

/** [folders] with [folder] added at the end (one already there by its URI stays where it is, renamed). */
internal fun withProjectFolder(folders: List<ProjectFolder>, folder: ProjectFolder): List<ProjectFolder> {
    val i = folders.indexOfFirst { it.uri == folder.uri }
    return if (i < 0) folders + folder else folders.toMutableList().also { it[i] = folder }
}

internal fun withoutProjectFolder(folders: List<ProjectFolder>, uri: String): List<ProjectFolder> =
    folders.filterNot { it.uri == uri }

/** Text ⇄ list: a line per folder, `uri<TAB>name`. Unreadable lines and repeats are dropped. */
internal fun encodeProjectFolders(folders: List<ProjectFolder>): String =
    folders.joinToString("\n") { "${flat(it.uri)}\t${flat(it.name)}" }

internal fun decodeProjectFolders(text: String): List<ProjectFolder> =
    text.lineSequence().mapNotNull { line ->
        val tab = line.indexOf('\t')
        if (tab <= 0) return@mapNotNull null
        ProjectFolder(line.substring(tab + 1).ifBlank { "folder" }, line.substring(0, tab))
    }.distinctBy { it.uri }.toList()

private fun flat(text: String) = text.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ')

/** The path walked into a folder: (document id, name) per step; empty: the folder itself. */
internal fun pathLabel(root: String, steps: List<Pair<String, String>>): String =
    (listOf(root) + steps.map { it.second }).joinToString(" › ")

/** Keeps the project folders in the app's preferences. */
class ProjectFoldersStore(context: Context) {
    private val prefs: SharedPreferences = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun load(): List<ProjectFolder> = runCatching {
        prefs.getString(KEY, null)?.let(::decodeProjectFolders).orEmpty()
    }.getOrElse {
        Log.w("DwgViewer", "project folders unreadable; starting empty", it)
        emptyList()
    }

    fun save(folders: List<ProjectFolder>) {
        prefs.edit().putString(KEY, encodeProjectFolders(folders)).apply()
    }

    private companion object {
        const val FILE = "project_folders"
        const val KEY = "list"
    }
}

/** Reads folders of a document tree through the Storage Access Framework. Call off the main thread. */
object FolderReader {
    private val COLUMNS = arrayOf(
        DocumentsContract.Document.COLUMN_DOCUMENT_ID,
        DocumentsContract.Document.COLUMN_DISPLAY_NAME,
        DocumentsContract.Document.COLUMN_MIME_TYPE,
        DocumentsContract.Document.COLUMN_SIZE,
        DocumentsContract.Document.COLUMN_LAST_MODIFIED,
    )

    /** The tree's own name, as its provider shows it (null if it will not say). */
    fun treeName(context: Context, tree: Uri): String? = runCatching {
        val doc = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        context.contentResolver.query(doc, arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME), null, null, null)
            ?.use { c -> if (c.moveToFirst()) c.getString(0) else null }
    }.onFailure { Log.w("DwgViewer", "$tree: name not read", it) }.getOrNull()

    /**
     * What the folder [documentId] of [tree] holds (null: the tree's top).
     * Throws when the provider cannot list it (the grant was revoked, the
     * card taken out): the caller shows why.
     */
    fun children(context: Context, tree: Uri, documentId: String?): List<FolderEntry> {
        val parent = documentId ?: DocumentsContract.getTreeDocumentId(tree)
        val uri = DocumentsContract.buildChildDocumentsUriUsingTree(tree, parent)
        val cursor = context.contentResolver.query(uri, COLUMNS, null, null, null)
            ?: error("the folder cannot be read")
        return cursor.use { c ->
            buildList {
                while (c.moveToNext()) {
                    val id = c.getString(0) ?: continue
                    add(
                        FolderEntry(
                            name = c.getString(1) ?: id,
                            documentId = id,
                            isFolder = c.getString(2) == DocumentsContract.Document.MIME_TYPE_DIR,
                            size = if (c.isNull(3)) 0 else c.getLong(3),
                            modified = if (c.isNull(4)) 0 else c.getLong(4),
                        ),
                    )
                }
            }
        }
    }

    /** The URI that opens [documentId] of [tree] (readable through the tree's grant). */
    fun documentUri(tree: Uri, documentId: String): Uri = DocumentsContract.buildDocumentUriUsingTree(tree, documentId)
}
