package ir.behinlabs.cadviewer

import android.content.Context
import android.util.Log
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.io.InputStream

/**
 * The fonts the APK ships (assets `shx/` and `ttf/`, made by the
 * `bundleFonts` Gradle task), copied out to app storage once so the renderer
 * can read them as files. The copy is redone only when the shipped set changes.
 */
object BundledFonts {
    private const val TAG = "BundledFonts"

    /** The asset folders, one per kind of font. */
    private val KINDS = listOf("shx", "ttf")

    @Volatile private var ready: List<File>? = null

    /**
     * The folders holding the shipped fonts, copying them there first if
     * needed (a few seconds, once): call off the main thread. Concurrent
     * callers wait for the one copy. A kind this build does not ship, or whose
     * copy failed, is left out (and the failed copy tried again next time).
     */
    fun dirs(context: Context): List<File> {
        ready?.let { return it }
        synchronized(this) {
            ready?.let { return it }
            val assets = context.applicationContext.assets
            var failed = false
            val dirs = KINDS.mapNotNull { kind ->
                val target = File(context.noBackupFilesDir, kind)
                try {
                    when (install({ name -> assets.open("$kind/$name") }, target)) {
                        Installed.NONE -> null.also { Log.i(TAG, "this build ships no $kind fonts") }
                        Installed.COPIED -> target.also { Log.i(TAG, "installed the shipped $kind fonts") }
                        Installed.CURRENT -> target
                    }
                } catch (e: IOException) {
                    Log.e(TAG, "cannot install the shipped $kind fonts", e)
                    failed = true
                    null
                }
            }
            if (!failed) ready = dirs
            return dirs
        }
    }

    /** Starts the copy in the background, so the first drawing need not wait. */
    fun warmUp(context: Context) {
        val app = context.applicationContext
        Thread({ dirs(app) }, "fonts").apply { isDaemon = true }.start()
    }
}

internal enum class Installed {
    /** The fonts were copied to the target. */
    COPIED,

    /** The target already held these fonts. */
    CURRENT,

    /** No fonts are shipped (no index); a copy from an earlier build is removed. */
    NONE,
}

/**
 * Copies the fonts listed in `index.txt` (from [open]) into [target], unless
 * [target] already holds that very index. The copy goes to a sibling folder
 * that replaces [target] at the end, and the index is written last, so an
 * interrupted copy is redone rather than used. Fonts no longer listed (a
 * build with fewer) go with the old folder.
 */
@Throws(IOException::class)
internal fun install(open: (String) -> InputStream, target: File): Installed {
    val index = try {
        open(INDEX).use { it.readBytes() }
    } catch (e: FileNotFoundException) {
        if (target.exists() && !target.deleteRecursively()) throw IOException("cannot remove the old $target")
        return Installed.NONE
    }
    val names = indexNames(index.decodeToString())
    if (names.isEmpty()) throw IOException("$INDEX lists no fonts")
    val installed = File(target, INDEX)
    if (installed.isFile && installed.readBytes().contentEquals(index)) return Installed.CURRENT

    val parent = target.absoluteFile.parentFile ?: throw IOException("no parent folder for $target")
    val staging = File(parent, target.name + ".new")
    staging.deleteRecursively()
    if (!staging.mkdirs()) throw IOException("cannot create $staging")
    for (name in names) {
        open(name).use { input -> File(staging, name).outputStream().use { input.copyTo(it) } }
    }
    File(staging, INDEX).writeBytes(index)
    if (target.exists() && !target.deleteRecursively()) throw IOException("cannot remove the old $target")
    if (!staging.renameTo(target)) throw IOException("cannot move $staging to $target")
    return Installed.COPIED
}

private const val INDEX = "index.txt"

/** The file names in an index (`name<TAB>size<TAB>crc32` lines); unsafe ones are an error. */
@Throws(IOException::class)
internal fun indexNames(index: String): List<String> =
    index.lineSequence().filter { it.isNotBlank() }.map { line ->
        val name = line.substringBefore('\t')
        if (name.isEmpty() || name == INDEX || name.startsWith(".") || '/' in name || '\\' in name) {
            throw IOException("unsafe font name in $INDEX: $name")
        }
        name
    }.toList()
