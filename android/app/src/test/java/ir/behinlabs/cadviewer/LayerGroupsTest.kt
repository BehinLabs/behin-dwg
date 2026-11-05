package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LayerGroupsTest {
    private val topo = listOf(
        "0", "TOPO-CONT-MAJ", "PNT-NUM", "TOPO-CONT-MIN", "Defpoints",
        "PNT-ELEV", "topo_spot", "PNT-DESC", "WALL-1", "site|TOPO-X", "site|TOPO-Y",
    )

    @Test fun keyIsThePrefixBeforeTheFirstSeparator() {
        assertEquals("TOPO", layerGroupKey("TOPO-CONT-MAJ"))
        assertEquals("PNT", layerGroupKey("PNT_ELEV"))
        assertEquals("A", layerGroupKey("A.WALL"))
        assertEquals("Road", layerGroupKey("Road edge"))
        assertEquals("site|TOPO", layerGroupKey("site|TOPO-X"))
    }

    @Test fun namesWithoutAPrefixHaveNoGroup() {
        assertNull(layerGroupKey("0"))
        assertNull(layerGroupKey("Defpoints"))
        assertNull(layerGroupKey("-X"))
        assertNull(layerGroupKey("X-"))
        assertNull(layerGroupKey(""))
    }

    @Test fun groupsGatherByPrefixIgnoringCaseAndDropLoneLayers() {
        val groups = layerGroups(topo)
        assertEquals(listOf("PNT", "site|TOPO", "TOPO"), groups.map { it.key })
        assertEquals(listOf(2, 5, 7), groups[0].indices)
        // `topo_spot` joins TOPO; the key keeps the first spelling.
        assertEquals(listOf(1, 3, 6), groups[2].indices)
        assertTrue(groups.none { it.key == "WALL" })
    }

    @Test fun visibilityIsAllSomeOrNone() {
        val g = LayerGroup("PNT", listOf(0, 2))
        assertEquals(GroupVisibility.All, g.visibility(listOf(true, false, true)))
        assertEquals(GroupVisibility.Some, g.visibility(listOf(true, false, false)))
        assertEquals(GroupVisibility.None, g.visibility(listOf(false, true, false)))
        // A stale index (the layers changed under the sheet) counts as off.
        assertEquals(GroupVisibility.Some, LayerGroup("X", listOf(0, 9)).visibility(listOf(true)))
    }

    @Test fun tapTurnsAPartlyShownGroupOnAndAFullOneOff() {
        assertFalse(groupTapTurnsOn(GroupVisibility.All))
        assertTrue(groupTapTurnsOn(GroupVisibility.Some))
        assertTrue(groupTapTurnsOn(GroupVisibility.None))
    }

    @Test fun onlyGroupSplitsEveryLayer() {
        val (on, off) = onlyGroup(LayerGroup("PNT", listOf(1, 3)), 5)
        assertEquals(listOf(1, 3), on)
        assertEquals(listOf(0, 2, 4), off)
    }

    @Test fun aStateRestoresByNameAndTurnsNewLayersOff() {
        val names = listOf("0", "TOPO-A", "PNT-1")
        val s = captureLayerState("  Points  ", names, listOf(true, false, true))
        assertEquals(LayerState("Points", setOf("0", "PNT-1")), s)
        // The drawing changed: a layer was added and the order moved; case differs.
        val (on, off) = applyLayerState(s, listOf("pnt-1", "NEW", "TOPO-A", "0"))
        assertEquals(listOf(0, 3), on)
        assertEquals(listOf(1, 2), off)
    }

    @Test fun savingANameAgainReplacesItInPlace() {
        val a = LayerState("A", setOf("0"))
        val b = LayerState("B", setOf("1"))
        val a2 = LayerState("a", setOf("2"))
        assertEquals(listOf(a2, b), withLayerState(listOf(a, b), a2))
        assertEquals(listOf(a, b), withLayerState(listOf(a), b))
        assertEquals(listOf(b), withoutLayerState(listOf(a, b), "a"))
    }

    @Test fun statesRoundTripThroughText() {
        val states = listOf(
            LayerState("Points only", setOf("PNT-1", "PNT 2", "0")),
            LayerState("All\toff", emptySet()),
        )
        val back = decodeLayerStates(encodeLayerStates(states))
        assertEquals(listOf("Points only", "All off"), back.map { it.name })
        assertEquals(states[0].on, back[0].on)
        assertEquals(emptySet<String>(), back[1].on)
    }

    @Test fun unreadableAndRepeatedStatesAreDropped() {
        assertEquals(emptyList<LayerState>(), decodeLayerStates(""))
        val back = decodeLayerStates("\tX\nA\t0\na\t1")
        assertEquals(listOf(LayerState("A", setOf("0"))), back)
    }

    @Test fun naturalOrderReadsNumbers() {
        val sorted = listOf("PNT-10", "pnt-2", "PNT-1", "PNT-01", "PNT", "Pnt-2a").sortedWith(NaturalOrder)
        assertEquals(listOf("PNT", "PNT-1", "PNT-01", "pnt-2", "Pnt-2a", "PNT-10"), sorted)
        assertEquals(0, NaturalOrder.compare("a1", "a1"))
        assertTrue(NaturalOrder.compare("A", "a") != 0) // total: distinct names never tie
        // Numbers longer than a Long still compare.
        assertTrue(NaturalOrder.compare("x99999999999999999999", "x100000000000000000000") < 0)
    }
}
