package ir.behinlabs.cadviewer

import android.content.Context
import android.content.SharedPreferences
import android.util.Log

/**
 * Layers grouped by their name's prefix, so a survey drawing's dozens of
 * `TOPO-*` and `PNT-*` layers turn on and off together. The prefix is the
 * name up to its first separator (`-`, `_`, `.` or a space); an xref's
 * layers (`site|TOPO-CONT`) keep the xref in front (`site|TOPO`).
 */
private val SEPARATORS = charArrayOf('-', '_', '.', ' ')

/** The group a layer belongs to, or null when its name has no prefix (`0`, `Defpoints`, `-X`). */
internal fun layerGroupKey(name: String): String? {
    val bar = name.lastIndexOf('|')
    val own = name.substring(bar + 1)
    val cut = own.indexOfAny(SEPARATORS)
    if (cut <= 0 || cut == own.length - 1) return null
    return name.substring(0, bar + 1) + own.substring(0, cut)
}

/** How many of a group's layers are on. */
enum class GroupVisibility { All, Some, None }

/** A group: its prefix and the layers (their indices in the drawing's list) it holds. */
data class LayerGroup(val key: String, val indices: List<Int>) {
    fun visibility(visible: List<Boolean>): GroupVisibility {
        val on = indices.count { visible.getOrElse(it) { false } }
        return when (on) {
            indices.size -> GroupVisibility.All
            0 -> GroupVisibility.None
            else -> GroupVisibility.Some
        }
    }
}

/**
 * The groups of [names] with at least [min] layers (a lone `WALL-1` is no
 * group), by prefix without regard to case, in name order. One pass: O(n).
 */
internal fun layerGroups(names: List<String>, min: Int = 2): List<LayerGroup> {
    val byKey = LinkedHashMap<String, Pair<String, MutableList<Int>>>()
    names.forEachIndexed { i, name ->
        val key = layerGroupKey(name) ?: return@forEachIndexed
        byKey.getOrPut(key.uppercase()) { key to mutableListOf() }.second.add(i)
    }
    return byKey.values
        .filter { it.second.size >= min }
        .map { LayerGroup(it.first, it.second) }
        .sortedWith(compareBy(NaturalOrder) { it.key })
}

/** What a tap on a group's chip does: a group that is all on goes off, any other comes on. */
internal fun groupTapTurnsOn(v: GroupVisibility): Boolean = v != GroupVisibility.All

/** The layers to turn on and off to show only [group] ([count] layers in all). */
internal fun onlyGroup(group: LayerGroup, count: Int): Pair<List<Int>, List<Int>> {
    val inGroup = group.indices.toHashSet()
    return (0 until count).partition { it in inGroup }
}

/**
 * A named layer state, as AutoCAD's Layer States Manager keeps them: which
 * layers were on, by name (indices change when the drawing is edited).
 */
data class LayerState(val name: String, val on: Set<String>)

/** The state of the layers now, under [name]. */
internal fun captureLayerState(name: String, names: List<String>, visible: List<Boolean>): LayerState =
    LayerState(name.trim(), names.filterIndexed { i, _ -> visible.getOrElse(i) { false } }.toSet())

/**
 * The layers to turn on and off to restore [state]. A layer the state does
 * not name (added since) goes off, as AutoCAD restores "layers not in the
 * state" off when asked; names compare without regard to case, as layer
 * names do.
 */
internal fun applyLayerState(state: LayerState, names: List<String>): Pair<List<Int>, List<Int>> {
    val on = state.on.mapTo(HashSet()) { it.uppercase() }
    return names.indices.partition { names[it].uppercase() in on }
}

/** [states] with [state] in place of one of its name (or added at the end). */
internal fun withLayerState(states: List<LayerState>, state: LayerState): List<LayerState> {
    val i = states.indexOfFirst { it.name.equals(state.name, ignoreCase = true) }
    return if (i < 0) states + state else states.toMutableList().also { it[i] = state }
}

internal fun withoutLayerState(states: List<LayerState>, name: String): List<LayerState> =
    states.filterNot { it.name.equals(name, ignoreCase = true) }

/**
 * Text ⇄ states: a line per state, its name then the layers that are on,
 * separated by tabs. Layer names cannot hold a tab or a newline in a DWG; a
 * state's name has them flattened to spaces.
 */
internal fun encodeLayerStates(states: List<LayerState>): String =
    states.joinToString("\n") { s -> (listOf(flatten(s.name)) + s.on.sorted()).joinToString("\t") }

internal fun decodeLayerStates(text: String): List<LayerState> =
    text.lineSequence().mapNotNull { line ->
        val parts = line.split('\t')
        val name = parts.first().trim()
        if (name.isEmpty()) null else LayerState(name, parts.drop(1).filter { it.isNotEmpty() }.toSet())
    }.distinctBy { it.name.uppercase() }.toList()

private fun flatten(text: String) = text.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ').trim()

/**
 * Orders text as people read numbers in it: `PNT-2` before `PNT-10`.
 * Digits runs compare by value (then by length, so `01` follows `1`);
 * the rest without regard to case.
 */
object NaturalOrder : Comparator<String> {
    override fun compare(a: String, b: String): Int {
        var i = 0
        var j = 0
        while (i < a.length && j < b.length) {
            val ca = a[i]
            val cb = b[j]
            if (ca.isDigit() && cb.isDigit()) {
                val ei = digitsEnd(a, i)
                val ej = digitsEnd(b, j)
                val c = compareDigits(a.substring(i, ei), b.substring(j, ej))
                if (c != 0) return c
                i = ei
                j = ej
            } else {
                val c = ca.lowercaseChar().compareTo(cb.lowercaseChar())
                if (c != 0) return c
                i++
                j++
            }
        }
        val rest = (a.length - i).compareTo(b.length - j)
        return if (rest != 0) rest else a.compareTo(b)
    }

    private fun digitsEnd(s: String, from: Int): Int {
        var k = from
        while (k < s.length && s[k].isDigit()) k++
        return k
    }

    private fun compareDigits(x: String, y: String): Int {
        val tx = x.trimStart('0')
        val ty = y.trimStart('0')
        if (tx.length != ty.length) return tx.length.compareTo(ty.length)
        val c = tx.compareTo(ty)
        return if (c != 0) c else x.length.compareTo(y.length)
    }
}

/** Keeps each drawing's named layer states in the app's private preferences. */
class LayerStateStore(context: Context) {
    private val prefs: SharedPreferences = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun load(drawing: DrawingKey): List<LayerState> = runCatching {
        prefs.getString(drawing.id, null)?.let(::decodeLayerStates).orEmpty()
    }.getOrElse {
        Log.w("DwgViewer", "layer states of '${drawing.name}' unreadable; starting empty", it)
        emptyList()
    }

    fun save(drawing: DrawingKey, states: List<LayerState>) {
        prefs.edit().apply {
            if (states.isEmpty()) remove(drawing.id) else putString(drawing.id, encodeLayerStates(states))
        }.apply()
    }

    private companion object {
        const val FILE = "layer_states"
    }
}
