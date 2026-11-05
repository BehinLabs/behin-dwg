package ir.behinlabs.cadviewer

import android.content.Context
import android.util.Log
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.io.InputStream

/**
 * The SHX fonts the APK ships (assets `shx/`, made by the `bundleShxFonts`
 * Gradle task), copied out to app storage once so the renderer can read them
 * as files. The copy is redone only when the shipped set changes.
 */
object BundledFonts {
    private const val TAG = "BundledFonts"
    private const val ASSETS = "shx"

    @Volatile private var ready: File? = null
    @Volatile private var none = false

    /**
     * The folder holding the shipped fonts, copying them there first if needed
     * (about a second, once): call off the main thread. Concurrent callers
     * wait for the one copy. Null when this build ships no fonts
     * (`-PshxFonts=none`) or the copy failed; drawings then open without them.
     */
    fun dir(context: Context): File? {
        ready?.let { return it }
        if (none) return null
        synchronized(this) {
            ready?.let { return it }
            if (none) return null
            val assets = context.applicationContext.assets
            return try {
                val target = File(context.noBackupFilesDir, ASSETS)
                when (install({ name -> assets.open("$ASSETS/$name") }, target)) {
                    Installed.NONE -> {
                        Log.i(TAG, "this build ships no SHX fonts")
                        none = true
                        null
                    }
                    Installed.COPIED, Installed.CURRENT -> {
                        ready = target
                        target
                    }
                }
            } catch (e: IOException) {
                Log.e(TAG, "cannot install the shipped SHX fonts", e)
                null
            }
        }
    }

    /** Starts the copy in the background, so the first drawing need not wait. */
    fun warmUp(context: Context) {
        val app = context.applicationContext
        Thread({ dir(app) }, "shx-fonts").apply { isDaemon = true }.start()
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
