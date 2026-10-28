package ir.behinlabs.cadviewer

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight

// A blueprint blue, for devices before Android 12 (which have no Material
// You wallpaper colours).
private val LightColors = lightColorScheme(
    primary = Color(0xFF3D63C6),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFD9E2FF),
    onPrimaryContainer = Color(0xFF001945),
    secondary = Color(0xFF595E72),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFDDE2F9),
    onSecondaryContainer = Color(0xFF161C2C),
    tertiary = Color(0xFF006A60),
    onTertiary = Color(0xFFFFFFFF),
    tertiaryContainer = Color(0xFF9CF2E5),
    onTertiaryContainer = Color(0xFF00201C),
    error = Color(0xFFBA1A1A),
    onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFFFDAD6),
    onErrorContainer = Color(0xFF410002),
    background = Color(0xFFF9F9FF),
    onBackground = Color(0xFF191C20),
    surface = Color(0xFFF9F9FF),
    onSurface = Color(0xFF191C20),
    surfaceVariant = Color(0xFFE1E2EC),
    onSurfaceVariant = Color(0xFF44474E),
    outline = Color(0xFF74777F),
    outlineVariant = Color(0xFFC4C6D0),
)

private val DarkColors = darkColorScheme(
    primary = Color(0xFFB0C6FF),
    onPrimary = Color(0xFF002E69),
    primaryContainer = Color(0xFF23478F),
    onPrimaryContainer = Color(0xFFD9E2FF),
    secondary = Color(0xFFC1C6DD),
    onSecondary = Color(0xFF2B3042),
    secondaryContainer = Color(0xFF414659),
    onSecondaryContainer = Color(0xFFDDE2F9),
    tertiary = Color(0xFF80D5C9),
    onTertiary = Color(0xFF003730),
    tertiaryContainer = Color(0xFF005047),
    onTertiaryContainer = Color(0xFF9CF2E5),
    error = Color(0xFFFFB4AB),
    onError = Color(0xFF690005),
    errorContainer = Color(0xFF93000A),
    onErrorContainer = Color(0xFFFFDAD6),
    background = Color(0xFF111318),
    onBackground = Color(0xFFE2E2E9),
    surface = Color(0xFF111318),
    onSurface = Color(0xFFE2E2E9),
    surfaceVariant = Color(0xFF44474E),
    onSurfaceVariant = Color(0xFFC4C6D0),
    outline = Color(0xFF8E9099),
    outlineVariant = Color(0xFF44474E),
)

/** Vazirmatn (OFL), bundled for Persian: Roboto, the system font, has no good Persian glyphs. */
private val Vazirmatn = FontFamily(
    Font(R.font.vazirmatn_regular, FontWeight.Normal),
    Font(R.font.vazirmatn_medium, FontWeight.Medium),
    Font(R.font.vazirmatn_semibold, FontWeight.SemiBold),
    Font(R.font.vazirmatn_bold, FontWeight.Bold),
)

private fun TextStyle.inFamily(family: FontFamily) = copy(fontFamily = family)

/** Material 3's type scale set in [family]. */
private fun typographyIn(family: FontFamily): Typography = Typography().run {
    copy(
        displayLarge = displayLarge.inFamily(family),
        displayMedium = displayMedium.inFamily(family),
        displaySmall = displaySmall.inFamily(family),
        headlineLarge = headlineLarge.inFamily(family),
        headlineMedium = headlineMedium.inFamily(family),
        headlineSmall = headlineSmall.inFamily(family),
        titleLarge = titleLarge.inFamily(family),
        titleMedium = titleMedium.inFamily(family),
        titleSmall = titleSmall.inFamily(family),
        bodyLarge = bodyLarge.inFamily(family),
        bodyMedium = bodyMedium.inFamily(family),
        bodySmall = bodySmall.inFamily(family),
        labelLarge = labelLarge.inFamily(family),
        labelMedium = labelMedium.inFamily(family),
        labelSmall = labelSmall.inFamily(family),
    )
}

private val PersianTypography = typographyIn(Vazirmatn)
private val DefaultTypography = Typography()

/** Whether the wallpaper's Material You colours exist on this device. */
val dynamicColorAvailable: Boolean get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S

/**
 * Material 3 in the colours the settings ask for: the system's own (Material
 * You, from Android 12; the blueprint blue before), a preset, or a custom one.
 */
@Composable
fun DwgTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    settings: AppSettings = AppSettings(),
    content: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val persian = LocalConfiguration.current.locales[0]?.language == "fa"
    val scheme = remember(darkTheme, settings.colorSource, settings.seed) {
        when {
            settings.colorSource != ColorSource.System -> SeedPalette.scheme(settings.seed, darkTheme)
            dynamicColorAvailable ->
                if (darkTheme) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
            darkTheme -> DarkColors
            else -> LightColors
        }
    }
    MaterialTheme(
        colorScheme = scheme,
        typography = if (persian) PersianTypography else DefaultTypography,
        content = content,
    )
}
