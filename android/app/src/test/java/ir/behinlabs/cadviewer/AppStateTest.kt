package ir.behinlabs.cadviewer

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AppStateTest {
    /** Wireframe carried into a 2D layout, where its toggle is hidden, stuck on. */
    @Test fun leavingALayoutTurnsWireframeOff() {
        val state = AppState()
        state.wireframe = true
        assertTrue(state.dropWireframe())
        assertFalse(state.wireframe)
    }

    /** Opening lasts from the start of an open until the drawing is on screen or failed. */
    @Test fun openingFollowsTheLoad() {
        val state = AppState()
        assertFalse(state.opening)
        state.unloading = true
        assertTrue(state.opening)
        state.unloading = false
        assertFalse(state.opening)
    }

    @Test fun shadedStaysShadedWithoutARebuild() {
        val state = AppState()
        assertFalse(state.dropWireframe())
        assertFalse(state.wireframe)
    }
}
