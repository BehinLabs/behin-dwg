package ir.behinlabs.cadviewer

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SnapGateTest {
    @Test fun aStillProbeIsQueriedOnce() {
        val gate = SnapGate<String>(50)
        assertTrue(gate.tryStart("a", 0))
        gate.finish("a")
        for (t in 100L..10_000L step 16) assertFalse("re-queried at $t", gate.tryStart("a", t))
        assertTrue(gate.isAnswered("a"))
    }

    @Test fun oneQueryAtATime() {
        val gate = SnapGate<String>(50)
        assertTrue(gate.tryStart("a", 0))
        assertFalse(gate.tryStart("b", 1_000))
        gate.finish(null)
        assertTrue(gate.tryStart("b", 1_000))
    }

    @Test fun aMovedProbeIsQueriedAfterTheInterval() {
        val gate = SnapGate<String>(50)
        assertTrue(gate.tryStart("a", 0))
        gate.finish("a")
        assertFalse(gate.isAnswered("b"))
        assertFalse(gate.tryStart("b", 49))
        assertTrue(gate.tryStart("b", 50))
    }

    @Test fun aStaleResultLeavesTheProbeUnanswered() {
        val gate = SnapGate<String>(50)
        assertTrue(gate.tryStart("a", 0))
        gate.finish(null)
        assertFalse(gate.isAnswered("a"))
        assertTrue(gate.tryStart("a", 50))
    }
}
