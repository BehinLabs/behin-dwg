package ir.behinlabs.cadviewer

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FramePreviewTest {
    @Test
    fun aPortraitScreenGivesItsWidthAboutTheMiddle() {
        assertArrayEquals(intArrayOf(0, 560, 1080), previewSquare(1080, 2200))
    }

    @Test
    fun aLandscapeScreenGivesItsHeightAboutTheMiddle() {
        assertArrayEquals(intArrayOf(560, 0, 1080), previewSquare(2200, 1080))
    }

    @Test
    fun anEmptySurfaceHasNoPreview() {
        assertNull(previewSquare(0, 100))
        assertNull(previewSquare(100, 0))
    }

    @Test
    fun rowsComeOutTopFirst() {
        val bottomFirst = byteArrayOf(1, 2, 3, 4, 5, 6)
        assertArrayEquals(byteArrayOf(5, 6, 3, 4, 1, 2), flipRows(bottomFirst, 2))
    }

    @Test
    fun oneRowIsItself() {
        assertArrayEquals(byteArrayOf(1, 2, 3, 4), flipRows(byteArrayOf(1, 2, 3, 4), 4))
    }

    @Test(expected = IllegalArgumentException::class)
    fun partRowsAreRefused() {
        flipRows(byteArrayOf(1, 2, 3), 2)
    }
}
