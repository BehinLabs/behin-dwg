package ir.behinlabs.cadviewer

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.ui.graphics.Color
import kotlin.math.atan2
import kotlin.math.cbrt
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin

/** A preset colour for the scheme. */
class Preset(val argb: Int)

/**
 * A Material 3 colour scheme grown from one colour, the way Material You grows
 * one from the wallpaper: tonal palettes of the seed's hue, read at the tones
 * the M3 spec assigns to each role.
 *
 * Tones are CIE L* and chroma is CIE LCh's, which tracks Material's HCT closely
 * enough for a scheme (HCT swaps the hue for CAM16's); a colour outside the sRGB
 * gamut loses chroma until it fits.
 */
object SeedPalette {
    val presets = listOf(
        Preset(0xFF3D63C6.toInt()),
        Preset(0xFF006A60.toInt()),
        Preset(0xFF3F7B2F.toInt()),
        Preset(0xFF9A6A00.toInt()),
        Preset(0xFFB5481B.toInt()),
        Preset(0xFFBA1A1A.toInt()),
        Preset(0xFFB02B76.toInt()),
        Preset(0xFF6B4FC4.toInt()),
    )

    const val MIN_CHROMA = 24.0
    const val MAX_CHROMA = 100.0

    /** The seed colour of a hue (degrees) and chroma: a mid-tone, which is what the sliders compose. */
    fun seed(hue: Double, chroma: Double): Int = fromLch(55.0, chroma, hue)

    /** Hue (degrees) and chroma of an ARGB colour in CIE LCh. */
    fun hueChroma(argb: Int): Pair<Double, Double> {
        val (_, a, b) = toLab(argb)
        val h = Math.toDegrees(atan2(b, a)).let { if (it < 0) it + 360 else it }
        return h to hypot(a, b)
    }

    fun scheme(seed: Int, dark: Boolean): ColorScheme {
        val (hue, chroma) = hueChroma(seed)
        val primary = Palette(hue, chroma.coerceIn(MIN_CHROMA, MAX_CHROMA))
        val secondary = Palette(hue, 16.0)
        val tertiary = Palette((hue + 60) % 360, 24.0)
        val neutral = Palette(hue, 4.0)
        val neutralVariant = Palette(hue, 8.0)
        val error = Palette(25.0, 84.0)
        return if (dark) {
            darkColorScheme(
                primary = primary(80), onPrimary = primary(20),
                primaryContainer = primary(30), onPrimaryContainer = primary(90),
                inversePrimary = primary(40),
                secondary = secondary(80), onSecondary = secondary(20),
                secondaryContainer = secondary(30), onSecondaryContainer = secondary(90),
                tertiary = tertiary(80), onTertiary = tertiary(20),
                tertiaryContainer = tertiary(30), onTertiaryContainer = tertiary(90),
                error = error(80), onError = error(20),
                errorContainer = error(30), onErrorContainer = error(90),
                background = neutral(6), onBackground = neutral(90),
                surface = neutral(6), onSurface = neutral(90),
                surfaceVariant = neutralVariant(30), onSurfaceVariant = neutralVariant(80),
                surfaceTint = primary(80),
                inverseSurface = neutral(90), inverseOnSurface = neutral(20),
                outline = neutralVariant(60), outlineVariant = neutralVariant(30),
                surfaceDim = neutral(6), surfaceBright = neutral(24),
                surfaceContainerLowest = neutral(4), surfaceContainerLow = neutral(10),
                surfaceContainer = neutral(12), surfaceContainerHigh = neutral(17),
                surfaceContainerHighest = neutral(22),
            )
        } else {
            lightColorScheme(
                primary = primary(40), onPrimary = primary(100),
                primaryContainer = primary(90), onPrimaryContainer = primary(10),
                inversePrimary = primary(80),
                secondary = secondary(40), onSecondary = secondary(100),
                secondaryContainer = secondary(90), onSecondaryContainer = secondary(10),
                tertiary = tertiary(40), onTertiary = tertiary(100),
                tertiaryContainer = tertiary(90), onTertiaryContainer = tertiary(10),
                error = error(40), onError = error(100),
                errorContainer = error(90), onErrorContainer = error(10),
                background = neutral(98), onBackground = neutral(10),
                surface = neutral(98), onSurface = neutral(10),
                surfaceVariant = neutralVariant(90), onSurfaceVariant = neutralVariant(30),
                surfaceTint = primary(40),
                inverseSurface = neutral(20), inverseOnSurface = neutral(95),
                outline = neutralVariant(50), outlineVariant = neutralVariant(80),
                surfaceDim = neutral(87), surfaceBright = neutral(98),
                surfaceContainerLowest = neutral(100), surfaceContainerLow = neutral(96),
                surfaceContainer = neutral(94), surfaceContainerHigh = neutral(92),
                surfaceContainerHighest = neutral(90),
            )
        }
    }

    /** One hue and chroma, read at a tone (0 black … 100 white). */
    private class Palette(val hue: Double, val chroma: Double) {
        operator fun invoke(tone: Int): Color = Color(fromLch(tone.toDouble(), chroma, hue))
    }

    // CIE L*a*b* (D65) <-> sRGB.

    private const val XN = 0.95047
    private const val ZN = 1.08883

    private fun srgbToLinear(c: Double) = if (c <= 0.04045) c / 12.92 else ((c + 0.055) / 1.055).pow(2.4)

    private fun linearToSrgb(c: Double) = if (c <= 0.0031308) c * 12.92 else 1.055 * c.pow(1 / 2.4) - 0.055

    private fun toLab(argb: Int): Triple<Double, Double, Double> {
        val r = srgbToLinear(((argb shr 16) and 0xFF) / 255.0)
        val g = srgbToLinear(((argb shr 8) and 0xFF) / 255.0)
        val b = srgbToLinear((argb and 0xFF) / 255.0)
        val x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / XN
        val y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b
        val z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / ZN
        fun f(t: Double) = if (t > 216.0 / 24389) cbrt(t) else (24389.0 / 27 * t + 16) / 116
        val (fx, fy, fz) = Triple(f(x), f(y), f(z))
        return Triple(116 * fy - 16, 500 * (fx - fy), 200 * (fy - fz))
    }

    /** The in-gamut sRGB colour of the tone and hue with at most this chroma. */
    private fun fromLch(l: Double, chroma: Double, hue: Double): Int {
        if (l <= 0) return 0xFF000000.toInt()
        if (l >= 100) return 0xFFFFFFFF.toInt()
        labToArgb(l, chroma, hue)?.let { return it }
        // Bisect the chroma that still fits the gamut: the fit is monotonic in chroma.
        var lo = 0.0
        var hi = chroma
        var best = labToArgb(l, 0.0, hue) ?: 0xFF000000.toInt()
        repeat(18) {
            val mid = (lo + hi) / 2
            val c = labToArgb(l, mid, hue)
            if (c != null) { best = c; lo = mid } else hi = mid
        }
        return best
    }

    /** null when the colour falls outside sRGB. */
    private fun labToArgb(l: Double, c: Double, hue: Double): Int? {
        val a = c * cos(Math.toRadians(hue))
        val b = c * sin(Math.toRadians(hue))
        val fy = (l + 16) / 116
        val fx = fy + a / 500
        val fz = fy - b / 200
        fun inv(t: Double) = if (t * t * t > 216.0 / 24389) t * t * t else (116 * t - 16) / (24389.0 / 27)
        val x = inv(fx) * XN
        val y = inv(fy)
        val z = inv(fz) * ZN
        val r = 3.2404542 * x - 1.5371385 * y - 0.4985314 * z
        val g = -0.9692660 * x + 1.8760108 * y + 0.0415560 * z
        val bl = 0.0556434 * x - 0.2040259 * y + 1.0572252 * z
        val eps = 0.0005
        if (r < -eps || r > 1 + eps || g < -eps || g > 1 + eps || bl < -eps || bl > 1 + eps) return null
        fun ch(v: Double) = (linearToSrgb(v.coerceIn(0.0, 1.0)) * 255).roundToInt()
        return (0xFF shl 24) or (ch(r) shl 16) or (ch(g) shl 8) or ch(bl)
    }
}
