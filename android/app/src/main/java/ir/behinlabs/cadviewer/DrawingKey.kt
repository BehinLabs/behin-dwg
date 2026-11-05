package ir.behinlabs.cadviewer

import java.security.MessageDigest

/**
 * Which drawing what is kept per drawing (its place, its recorded points)
 * belongs to: its name as shown, and where it was opened from (a document's
 * URI or a file's path). Two drawings of one name in different folders, or
 * `plan.dwg` and `plan.dxf`, are different drawings.
 */
data class DrawingKey(val name: String, val source: String) {
    /** A short, stable tag of the source (8 hex digits of its SHA-256). */
    val tag: String by lazy {
        MessageDigest.getInstance("SHA-256").digest(source.toByteArray(Charsets.UTF_8))
            .take(4).joinToString("") { "%02x".format(it) }
    }

    /** The prefix of the drawing's settings: its name and source tag. */
    val id: String get() = "$name#$tag"
}
