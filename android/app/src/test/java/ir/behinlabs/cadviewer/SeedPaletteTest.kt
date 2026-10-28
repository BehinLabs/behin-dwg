package ir.behinlabs.cadviewer

import androidx.compose.ui.graphics.toArgb
import kotlin.math.abs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SeedPaletteTest {
    private fun luminance(argb: Int): Double {
        fun lin(v: Int): Double = (v / 255.0).let { if (it <= 0.04045) it / 12.92 else Math.pow((it + 0.055) / 1.055, 2.4) }
        return 0.2126 * lin((argb shr 16) and 0xFF) + 0.7152 * lin((argb shr 8) and 0xFF) + 0.0722 * lin(argb and 0xFF)
    }

    private fun contrast(a: Int, b: Int): Double {
        val (hi, lo) = listOf(luminance(a), luminance(b)).sortedDescending()
        return (hi + 0.05) / (lo + 0.05)
    }

    @Test
    fun hueOfASeedSurvivesTheRoundTrip() {
        for (hue in listOf(0.0, 45.0, 120.0, 200.0, 280.0, 340.0)) {
            val (h, _) = SeedPalette.hueChroma(SeedPalette.seed(hue, 60.0))
            val d = abs(h - hue).let { minOf(it, 360 - it) }
            assertTrue("hue $hue came back as $h", d < 6.0)
        }
    }

    @Test
    fun schemeIsOpaqueAndLightOrDarkAsAsked() {
        for (preset in SeedPalette.presets) {
            val light = SeedPalette.scheme(preset.argb, dark = false)
            val dark = SeedPalette.scheme(preset.argb, dark = true)
            assertTrue(luminance(light.surface.toArgb()) > 0.8)
            assertTrue(luminance(dark.surface.toArgb()) < 0.05)
            assertEquals(0xFF, (light.primary.toArgb() ushr 24))
        }
    }

    @Test
    fun textRolesStayReadableOnTheirBackgrounds() {
        for (preset in SeedPalette.presets) for (dark in listOf(false, true)) {
            val s = SeedPalette.scheme(preset.argb, dark)
            val pairs = listOf(
                s.primary to s.onPrimary,
                s.primaryContainer to s.onPrimaryContainer,
                s.secondaryContainer to s.onSecondaryContainer,
                s.tertiaryContainer to s.onTertiaryContainer,
                s.surface to s.onSurface,
                s.errorContainer to s.onErrorContainer,
            )
            for ((bg, fg) in pairs) {
                val c = contrast(bg.toArgb(), fg.toArgb())
                assertTrue("contrast $c of ${preset.argb.toString(16)} dark=$dark", c >= 4.5)
            }
        }
    }

    @Test
    fun extremeSeedsStillMakeAScheme() {
        for (seed in listOf(0xFF000000.toInt(), 0xFFFFFFFF.toInt(), 0xFF00FF00.toInt(), 0xFF0000FF.toInt(), 0xFFFFFF00.toInt())) {
            for (dark in listOf(false, true)) {
                val s = SeedPalette.scheme(seed, dark)
                assertTrue(contrast(s.primary.toArgb(), s.onPrimary.toArgb()) >= 4.5)
            }
        }
    }

    @Test
    fun hexParsing() {
        assertEquals(0xFF3D63C6.toInt(), parseHex("#3D63C6"))
        assertEquals(0xFF3D63C6.toInt(), parseHex(" 3d63c6 "))
        assertNull(parseHex("#3D63C"))
        assertNull(parseHex("#GGGGGG"))
        assertNull(parseHex(""))
        assertNull(parseHex("-3D63C"))
    }
}
