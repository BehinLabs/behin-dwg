package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.dwg_android.Window

class RecentThumbsTest {
    @Test
    fun aWideDrawingGetsASquareWindowAboutItsCentre() {
        val w = squared(Window(0.0, 0.0, 100.0, 50.0))
        assertEquals(w.maxX - w.minX, w.maxY - w.minY, 1e-9)
        assertEquals(50.0, (w.minX + w.maxX) / 2, 1e-9)
        assertEquals(25.0, (w.minY + w.maxY) / 2, 1e-9)
        // The whole drawing fits, with room around it.
        assert(w.minX < 0.0 && w.maxX > 100.0 && w.minY < 0.0 && w.maxY > 50.0)
    }

    @Test
    fun aTallDrawingToo() {
        val w = squared(Window(-10.0, -40.0, 10.0, 40.0))
        assertEquals(w.maxX - w.minX, w.maxY - w.minY, 1e-9)
        assert(w.minY < -40.0 && w.maxY > 40.0)
    }

    @Test
    fun aPointStillHasASize() {
        val w = squared(Window(3.0, 3.0, 3.0, 3.0))
        assertEquals(1.0, w.maxX - w.minX, 1e-9)
    }
}
