import java.util.zip.CRC32

/** The kinds of font the app ships, each to its own asset folder. */
enum class FontKind(val dir: String, private val extensions: Set<String>) {
    SHX("shx", setOf("shx")),
    TTF("ttf", setOf("ttf", "otf", "ttc")),
    ;

    fun matches(name: String) = name.substringAfterLast('.', "").lowercase() in extensions

    companion object {
        fun of(name: String): FontKind? = entries.firstOrNull { it.matches(name) }
    }
}

/** A font file offered for the bundle: its name, where it is from, its bytes. */
class FontFile(val name: String, val source: String, val bytes: () -> ByteArray)

/** A font in the bundle. */
class BundledFont(val kind: FontKind, val name: String, val bytes: ByteArray) {
    /** Its line in the asset folder's `index.txt`: `name<TAB>size<TAB>crc32`. */
    fun indexLine(): String = "$name\t${bytes.size}\t${CRC32().apply { update(bytes) }.value}"
}

/** What [bundleFonts] chose, and what it left out and why. */
class FontBundle(
    val fonts: List<BundledFont>,
    /** Same bytes under a name that normalises alike: the renderer finds them anyway. */
    val aliases: Int,
    /** Named in the exclusion list. */
    val excluded: Int,
    /** A name taken by an earlier source; the later file is left out. */
    val clashes: List<String>,
    /** Names in the exclusion list that no font has: a typo, or a stale list. */
    val unmatched: Set<String>,
) {
    fun of(kind: FontKind) = fonts.filter { it.kind == kind }
}

/** As the renderer's `norm_font_name`: letters and digits of the stem. */
fun normFontName(name: String): String =
    name.lowercase().substringBeforeLast('.').filter { it.isLetterOrDigit() }

/**
 * How [excluded] names a font: an SHX font by its stem (`txt`), a TrueType
 * font by its file name (`BNazanin.ttf`), case ignored.
 */
fun exclusionKey(kind: FontKind, name: String): String =
    if (kind == FontKind.SHX) name.lowercase().substringBeforeLast('.') else name.lowercase()

/** The names an exclusion list holds (`#` starts a comment; `txt.shx` is `txt`). */
fun parseExclusions(text: String): Set<String> =
    text.lineSequence()
        .map { it.substringBefore('#').trim().lowercase() }
        .filter { it.isNotEmpty() }
        .map { it.removeSuffix(".shx") }
        .toSet()

/**
 * The fonts to ship from [sources], highest priority first. Only the fonts of
 * a source in [excludable] are matched against [excluded]. A name taken by an
 * earlier source (case ignored) is a clash and left out; so is a file with the
 * same bytes as an earlier one whose name normalises alike.
 *
 * @throws IllegalArgumentException for a name unsafe as a file name.
 */
fun bundleFonts(
    sources: List<List<FontFile>>,
    excludable: Set<Int>,
    excluded: Set<String>,
): FontBundle {
    val fonts = ArrayList<BundledFont>()
    val names = HashMap<Pair<FontKind, String>, String>()
    val byNorm = HashMap<Pair<FontKind, String>, MutableList<ByteArray>>()
    val unmatched = excluded.toMutableSet()
    val clashes = ArrayList<String>()
    var aliases = 0
    var left = 0
    sources.forEachIndexed { i, files ->
        for (f in files.sortedBy { it.name.lowercase() }) {
            val kind = FontKind.of(f.name) ?: continue
            require(f.name.isNotEmpty() && !f.name.startsWith(".") && f.name.none { it < ' ' || it in "/\\" }) {
                "unsafe font name from ${f.source}: ${f.name}"
            }
            if (i in excludable) {
                val key = exclusionKey(kind, f.name)
                if (key in excluded) {
                    unmatched -= key
                    left++
                    continue
                }
            }
            val nameKey = kind to f.name.lowercase()
            val first = names[nameKey]
            if (first != null) {
                clashes += "${kind.dir}/${f.name}: kept $first, left out ${f.source}"
                continue
            }
            val bytes = f.bytes()
            val same = byNorm.getOrPut(kind to normFontName(f.name)) { mutableListOf() }
            if (same.any { it.contentEquals(bytes) }) {
                aliases++
                continue
            }
            same += bytes
            names[nameKey] = f.source
            fonts += BundledFont(kind, f.name, bytes)
        }
    }
    return FontBundle(fonts, aliases, left, clashes, unmatched)
}
