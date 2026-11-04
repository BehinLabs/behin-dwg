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

    @Test fun shadedStaysShadedWithoutARebuild() {
        val state = AppState()
        assertFalse(state.dropWireframe())
        assertFalse(state.wireframe)
    }
}
