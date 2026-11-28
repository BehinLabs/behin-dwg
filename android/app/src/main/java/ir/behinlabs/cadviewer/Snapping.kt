package ir.behinlabs.cadviewer

import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin
import uniffi.dwg_android.SnapKind

/**
 * The snap modes the user turns on and off, in the bit order of
 * `behin_dwg_render::snap::modes` (checked by `snaps::tests::bits_match_the_core`
 * on the Rust side and [SnapModeTest] here).
 */
enum class SnapMode(val kind: SnapKind) {
    End(SnapKind.END),
    Mid(SnapKind.MID),
    Center(SnapKind.CENTER),
    Node(SnapKind.NODE),
    Insert(SnapKind.INSERT),
    Intersection(SnapKind.INTERSECTION),
    Perpendicular(SnapKind.PERPENDICULAR),
    Nearest(SnapKind.NEAREST),
    ;

    val bit: Int get() = 1 shl ordinal

    companion object {
        /** The point-like snaps: what `default_snap_modes` returns. */
        val defaults: Int = setOf(End, Mid, Center, Node, Insert, Intersection).toMask()

        fun of(kind: SnapKind): SnapMode = entries.first { it.kind == kind }
    }
}

fun Set<SnapMode>.toMask(): Int = fold(0) { m, s -> m or s.bit }

fun snapModesOf(mask: Int): Set<SnapMode> = SnapMode.entries.filterTo(mutableSetOf()) { mask and it.bit != 0 }

/**
 * The marker of a snap kind, as AutoCAD draws them: line segments
 * (x0, y0, x1, y1) in a unit box (−1..1, y down). A square for an end, a
 * triangle for a midpoint, a circle for a centre, a circled cross for a node,
 * two squares for an insertion point, a cross for an intersection, ⊥ for a
 * perpendicular, an hourglass for the nearest point.
 */
fun snapGlyph(kind: SnapKind): List<FloatArray> {
    fun poly(vararg p: Float, closed: Boolean = true): List<FloatArray> {
        val n = p.size / 2
        val last = if (closed) n else n - 1
        return (0 until last).map { i ->
            val j = (i + 1) % n
            floatArrayOf(p[2 * i], p[2 * i + 1], p[2 * j], p[2 * j + 1])
        }
    }
    fun circle(r: Float): List<FloatArray> = (0 until 16).map { i ->
        val a0 = 2 * PI * i / 16
        val a1 = 2 * PI * (i + 1) / 16
        floatArrayOf((r * cos(a0)).toFloat(), (r * sin(a0)).toFloat(), (r * cos(a1)).toFloat(), (r * sin(a1)).toFloat())
    }
    val cross = listOf(floatArrayOf(-1f, -1f, 1f, 1f), floatArrayOf(-1f, 1f, 1f, -1f))
    return when (kind) {
        SnapKind.END -> poly(-1f, -1f, 1f, -1f, 1f, 1f, -1f, 1f)
        SnapKind.MID -> poly(0f, -1f, 1f, 1f, -1f, 1f)
        SnapKind.CENTER -> circle(1f)
        SnapKind.NODE -> circle(1f) + cross.map { s -> FloatArray(4) { s[it] * 0.7f } }
        SnapKind.INSERT -> poly(-1f, -1f, 0.2f, -1f, 0.2f, 0.2f, -1f, 0.2f) + poly(-0.2f, -0.2f, 1f, -0.2f, 1f, 1f, -0.2f, 1f)
        SnapKind.INTERSECTION -> cross
        SnapKind.PERPENDICULAR -> listOf(
            floatArrayOf(-1f, 1f, 1f, 1f),
            floatArrayOf(0f, 1f, 0f, -1f),
        )
        SnapKind.NEAREST -> poly(-1f, -1f, 1f, -1f, -1f, 1f, 1f, 1f)
    }
}
