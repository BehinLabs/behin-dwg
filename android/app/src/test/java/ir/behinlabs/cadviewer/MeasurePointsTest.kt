package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.dwg_android.SnapKind

class MeasurePointsTest {
    private val snap = SnapInfo(SnapKind.entries.first(), null)

    @Test fun aLateSnapMovesItsOwnTapNotTheLastOne() {
        // Tap A, tap B, then A's snap arrives: B stays.
        var pts = withTap(emptyList(), MeasureMode.Distance, MeasurePoint(0.0, 0.0, tap = 1))
        pts = withTap(pts, MeasureMode.Distance, MeasurePoint(10.0, 0.0, tap = 2))
        pts = withSnap(pts, 1, 0.5, 0.5, snap)
        assertEquals(listOf(0.5 to 0.5, 10.0 to 0.0), pts.map { it.x to it.y })
        assertEquals(listOf(true, false), pts.map { it.snapped })
    }

    @Test fun aSnapOfATapAlreadyGoneChangesNothing() {
        // Tap 3 starts a distance again; tap 2's snap then arrives.
        var pts = listOf(MeasurePoint(0.0, 0.0, tap = 1), MeasurePoint(1.0, 0.0, tap = 2))
        pts = withTap(pts, MeasureMode.Distance, MeasurePoint(5.0, 5.0, tap = 3))
        assertEquals(listOf(3L), pts.map { it.tap })
        assertEquals(pts, withSnap(pts, 2, 1.1, 0.1, snap))
        assertEquals(emptyList<MeasurePoint>(), withSnap(emptyList(), 2, 1.0, 1.0, snap))
    }

    @Test fun anAreaKeepsEveryTap() {
        var pts = emptyList<MeasurePoint>()
        for (k in 1L..4L) pts = withTap(pts, MeasureMode.Area, MeasurePoint(k.toDouble(), 0.0, tap = k))
        assertEquals(4, pts.size)
    }

    @Test fun anAngleTakesThreeTapsAndTheFourthStartsAgain() {
        var pts = emptyList<MeasurePoint>()
        for (k in 1L..3L) pts = withTap(pts, MeasureMode.Angle, MeasurePoint(k.toDouble(), 0.0, tap = k))
        assertEquals(3, pts.size)
        pts = withTap(pts, MeasureMode.Angle, MeasurePoint(9.0, 9.0, tap = 4))
        assertEquals(listOf(4L), pts.map { it.tap })
    }
}
