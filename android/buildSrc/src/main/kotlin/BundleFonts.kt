import java.util.zip.ZipFile
import org.gradle.api.DefaultTask
import org.gradle.api.GradleException
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.file.RegularFileProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.InputFile
import org.gradle.api.tasks.InputFiles
import org.gradle.api.tasks.Optional
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction

/**
 * The fonts the app ships, as the assets `shx/<name>` and `ttf/<name>`, each
 * folder with an `index.txt` (`name<TAB>size<TAB>crc32`) for the app to copy
 * them out and tell when its copy is stale (see `BundledFonts.kt`).
 *
 * Sources, highest priority first: [free] (in git), [extraFonts] (the
 * app's own Vazirmatn) and [archive] (fonts.zip, made by `merge-fonts.py`,
 * not in git: its fonts are not ours to license). [mode] (the `fonts` Gradle
 * property): `all` (the default), `free` (the archive without the fonts in
 * [nonfree]) or `none` (no fonts at all). Without the archive a debug build
 * ships the free fonts and warns; a [required] (release) build fails.
 */
abstract class BundleFonts : DefaultTask() {
    /** Unset when the archive is not there. */
    @get:Optional
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val archive: RegularFileProperty

    /** Where the archive was looked for, for the messages. */
    @get:Input
    abstract val archivePath: Property<String>

    @get:Input
    abstract val required: Property<Boolean>

    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val free: ConfigurableFileCollection

    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val extraFonts: ConfigurableFileCollection

    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val nonfree: RegularFileProperty

    @get:Input
    abstract val mode: Property<String>

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @TaskAction
    fun bundle() {
        val mode = mode.get()
        if (mode !in setOf("all", "free", "none")) {
            throw GradleException("fonts must be all, free or none, not \"$mode\"")
        }
        val out = outputDir.get().asFile
        FontKind.entries.forEach { out.resolve(it.dir).deleteRecursively() }
        if (mode == "none") {
            logger.lifecycle("Fonts: none bundled (fonts=none)")
            return
        }
        val onDisk = { files: Iterable<java.io.File> ->
            files.filter { it.isFile }.map { f -> FontFile(f.name, f.path) { f.readBytes() } }
        }
        val sources = mutableListOf(onDisk(free.files), onDisk(extraFonts.files))
        val zip = if (archive.isPresent) ZipFile(archive.get().asFile) else null
        if (zip == null) {
            val missing = "no font archive at ${archivePath.get()} (fonts=$mode)"
            if (required.get()) {
                throw GradleException("$missing: put fonts.zip there, pass -PfontsZip=<path>, or build with -Pfonts=none")
            }
            logger.warn("warning: $missing: this build ships only the free fonts")
        }
        val bundle = try {
            zip?.let { z ->
                sources += z.entries().asSequence()
                    .filter { !it.isDirectory }
                    .map { e -> FontFile(e.name.substringAfterLast('/'), "${archivePath.get()}:${e.name}") { z.getInputStream(e).use { it.readBytes() } } }
                    .toList()
            }
            val excluded = if (mode == "free") parseExclusions(nonfree.get().asFile.readText()) else emptySet()
            bundleFonts(sources, excludable = if (zip != null) setOf(2) else emptySet(), excluded = excluded)
        } catch (e: IllegalArgumentException) {
            throw GradleException(e.message ?: "bad font", e)
        } finally {
            zip?.close()
        }
        if (zip != null && bundle.unmatched.isNotEmpty()) {
            throw GradleException("${nonfree.get()} names fonts not in ${archivePath.get()}: ${bundle.unmatched.sorted()}")
        }
        bundle.clashes.forEach { logger.info("font clash: $it") }
        for (kind in FontKind.entries) {
            val fonts = bundle.of(kind)
            if (fonts.isEmpty()) continue
            val dir = out.resolve(kind.dir)
            if (!dir.mkdirs()) throw GradleException("cannot create $dir")
            fonts.forEach { dir.resolve(it.name).writeBytes(it.bytes) }
            dir.resolve("index.txt").writeText(fonts.joinToString("") { it.indexLine() + "\n" })
        }
        logger.lifecycle(
            "Fonts ($mode): ${bundle.of(FontKind.SHX).size} SHX and ${bundle.of(FontKind.TTF).size} TrueType " +
                "bundled; left out ${bundle.aliases} aliases, ${bundle.excluded} non-free, ${bundle.clashes.size} clashes",
        )
    }
}
