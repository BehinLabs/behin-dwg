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

    @Test fun googleSourcesAreHttpsTemplatesNamingTheTile() {
        for (p in listOf(BasemapProvider.GoogleSatellite, BasemapProvider.GoogleHybrid)) {
            val t = BasemapPrefs(provider = p).template()!!
            assertTrue(p.name, validTemplate(t))
        }
        assertTrue("lyrs=s&" in BasemapPrefs(BasemapProvider.GoogleSatellite).template()!!)
        assertTrue("lyrs=y&" in BasemapPrefs(BasemapProvider.GoogleHybrid).template()!!)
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

    @Test fun aStandInIsDrawnOnlyWhereATileIsMissing() {
        val a = Tile(14u, 10001u, 6701u)
        val b = Tile(14u, 10002u, 6701u)
        val parentOfA = parentOf(a, 2)!!
        // Both cached: just them, however many coarser tiles are cached too.
        val all = coverage(listOf(a, b), { true })
        assertEquals(listOf(a, b), all)
        // `a` is missing: its nearest cached ancestor stands in, under `b`.
        val cached = setOf(b, parentOfA, parentOf(a, 3)!!)
        assertEquals(listOf(parentOfA, b), coverage(listOf(a, b), { it in cached }))
        // Nothing cached anywhere: nothing to draw.
        assertEquals(emptyList<Tile>(), coverage(listOf(a, b), { false }))
        // Neighbours with one ancestor share it.
        assertEquals(1, coverage(listOf(a, a.copy(y = 6700u)), { it == parentOf(a, 1) }).size)
    }

    @Test fun aWindowNeedsAllFourCorners() {
        val w = windowOf(listOf(1.0 to 5.0, 9.0 to 2.0, 3.0 to 8.0, 7.0 to 4.0))!!
        assertEquals(listOf(1.0, 2.0, 9.0, 8.0), listOf(w.minX, w.minY, w.maxX, w.maxY))
        assertNull(windowOf(listOf(1.0 to 1.0, null, 2.0 to 2.0, 3.0 to 3.0)))
        assertNull(windowOf(emptyList()))
    }
}
