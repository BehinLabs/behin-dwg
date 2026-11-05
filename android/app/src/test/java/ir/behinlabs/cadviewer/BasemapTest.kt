package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.dwg_android.Tile

class BasemapTest {
    @Test fun onlyHttpsTemplatesNamingTheTileAreUsed() {
        assertTrue(validTemplate("https://tile.example/{z}/{x}/{y}.png"))
        assertTrue(validTemplate("  https://{s}.tile.example/{z}/{x}/{y}.png  "))
        assertFalse(validTemplate("http://tile.example/{z}/{x}/{y}.png"))
        assertFalse(validTemplate("https://tile.example/{z}/{x}.png"))
        assertFalse(validTemplate("https://"))
        assertFalse(validTemplate("https://a b/{z}/{x}/{y}"))
        assertFalse(validTemplate(""))
    }

    @Test fun theChosenProviderGivesTheTemplate() {
        assertEquals(OSM_TEMPLATE, BasemapPrefs().template())
        val custom = BasemapPrefs(BasemapProvider.Custom, "https://t/{z}/{x}/{y}")
        assertEquals("https://t/{z}/{x}/{y}", custom.template())
        assertNull(BasemapPrefs(BasemapProvider.Custom, "http://t/{z}/{x}/{y}").template())
        assertNull(BasemapPrefs(BasemapProvider.Custom).template())
    }

    @Test fun opacityStaysVisible() {
        assertEquals(BasemapPrefs.MIN_OPACITY, BasemapPrefs(opacity = 0f).coercedOpacity(), 0f)
        assertEquals(1f, BasemapPrefs(opacity = 7f).coercedOpacity(), 0f)
        assertEquals(BasemapPrefs.DEFAULT_OPACITY, BasemapPrefs(opacity = Float.NaN).coercedOpacity(), 0f)
    }

    @Test fun parentsAreTheCoarserTilesAbove() {
        val t = Tile(14u, 10001u, 6701u)
        assertEquals(Tile(13u, 5000u, 3350u), parentOf(t, 1))
        assertEquals(Tile(11u, 1250u, 837u), parentOf(t, 3))
        assertNull(parentOf(Tile(2u, 1u, 1u), 3))
        assertNull(parentOf(t, -1))
    }

    @Test fun aViewAsksForItsTilesAndTheCachedOnesAbove() {
        val t = Tile(14u, 10001u, 6701u)
        val all = withParents(listOf(t, Tile(14u, 10002u, 6701u)))
        // Coarsest first, so finer tiles are drawn over them; no tile twice.
        assertEquals(all.distinct(), all)
        assertEquals(11u, all.first().z)
        assertTrue(t in all && all.last().z == 14u)
        assertEquals(listOf(t), withParents(listOf(t), 0))
    }

    @Test fun aWindowNeedsAllFourCorners() {
        val w = windowOf(listOf(1.0 to 5.0, 9.0 to 2.0, 3.0 to 8.0, 7.0 to 4.0))!!
        assertEquals(listOf(1.0, 2.0, 9.0, 8.0), listOf(w.minX, w.minY, w.maxX, w.maxY))
        assertNull(windowOf(listOf(1.0 to 1.0, null, 2.0 to 2.0, 3.0 to 3.0)))
        assertNull(windowOf(emptyList()))
    }
}
