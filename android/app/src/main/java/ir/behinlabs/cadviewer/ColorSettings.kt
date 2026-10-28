package ir.behinlabs.cadviewer

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.unit.dp

/** The four roles that tell a scheme apart, as a strip of circles. */
@Composable
private fun SchemeStrip() {
    val c = MaterialTheme.colorScheme
    Row(Modifier.padding(horizontal = 16.dp, vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        listOf(c.primary, c.secondary, c.tertiary, c.primaryContainer, c.secondaryContainer).forEach {
            Box(Modifier.size(28.dp).clip(CircleShape).background(it))
        }
    }
}

/** Where the colours come from (the wallpaper, a preset, or a custom colour) and the custom editor. */
@OptIn(ExperimentalLayoutApi::class, ExperimentalMaterial3Api::class)
@Composable
fun ColorSettings(settings: AppSettings, onChange: (AppSettings) -> Unit) {
    SchemeStrip()
    FlowRow(
        Modifier.padding(horizontal = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (dynamicColorAvailable) {
            FilterChip(
                selected = settings.colorSource == ColorSource.System,
                onClick = { onChange(settings.copy(colorSource = ColorSource.System)) },
                label = { Text(stringResource(R.string.color_dynamic)) },
            )
        }
        FilterChip(
            selected = settings.colorSource == ColorSource.Preset,
            onClick = {
                val preset = SeedPalette.presets.firstOrNull { it.argb == settings.seed } ?: SeedPalette.presets.first()
                onChange(settings.copy(colorSource = ColorSource.Preset, seed = preset.argb))
            },
            label = { Text(stringResource(R.string.color_presets)) },
        )
        FilterChip(
            selected = settings.colorSource == ColorSource.Custom,
            onClick = { onChange(settings.copy(colorSource = ColorSource.Custom)) },
            label = { Text(stringResource(R.string.color_custom)) },
        )
    }
    when (settings.colorSource) {
        ColorSource.System -> Text(
            stringResource(R.string.color_dynamic_hint),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
        )
        ColorSource.Preset -> FlowRow(
            Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            SeedPalette.presets.forEach { p ->
                Swatch(Color(p.argb), p.argb == settings.seed, hex(p.argb)) {
                    onChange(settings.copy(seed = p.argb))
                }
            }
        }
        ColorSource.Custom -> CustomColor(settings.seed) { onChange(settings.copy(seed = it)) }
    }
}

/** Hue and vividness sliders (CIE LCh, as the scheme is made) and a hex field. */
@Composable
private fun CustomColor(seed: Int, onSeed: (Int) -> Unit) {
    val (h0, c0) = remember { SeedPalette.hueChroma(seed) }
    var hue by remember { mutableFloatStateOf(h0.toFloat()) }
    var chroma by remember { mutableFloatStateOf(c0.toFloat().coerceIn(SeedPalette.MIN_CHROMA.toFloat(), SeedPalette.MAX_CHROMA.toFloat())) }
    var text by remember { mutableStateOf(hex(seed)) }
    var invalid by remember { mutableStateOf(false) }

    fun compose() {
        val argb = SeedPalette.seed(hue.toDouble(), chroma.toDouble())
        text = hex(argb)
        invalid = false
        onSeed(argb)
    }

    val hues = remember { (0..12).map { Color(SeedPalette.seed(it * 30.0, 60.0)) } }
    val vivid = remember(hue) {
        listOf(SeedPalette.MIN_CHROMA, SeedPalette.MAX_CHROMA).map { Color(SeedPalette.seed(hue.toDouble(), it)) }
    }
    Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
        SliderRow(stringResource(R.string.hue), hue, 0f..360f, hues) { hue = it; compose() }
        SliderRow(
            stringResource(R.string.vividness), chroma,
            SeedPalette.MIN_CHROMA.toFloat()..SeedPalette.MAX_CHROMA.toFloat(), vivid,
        ) { chroma = it; compose() }
        OutlinedTextField(
            value = text,
            onValueChange = { v ->
                text = v.uppercase()
                val argb = parseHex(v)
                invalid = argb == null
                if (argb != null) {
                    val (h, c) = SeedPalette.hueChroma(argb)
                    hue = h.toFloat()
                    chroma = c.toFloat().coerceIn(SeedPalette.MIN_CHROMA.toFloat(), SeedPalette.MAX_CHROMA.toFloat())
                    onSeed(argb)
                }
            },
            label = { Text("#RRGGBB") },
            isError = invalid,
            singleLine = true,
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Characters, keyboardType = KeyboardType.Ascii),
            shape = RoundedCornerShape(16.dp),
            modifier = Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 8.dp),
        )
    }
}

/** A labelled slider whose track is painted with the colours it picks between. */
@Composable
private fun SliderRow(label: String, value: Float, range: ClosedFloatingPointRange<Float>, track: List<Color>, onChange: (Float) -> Unit) {
    Column(Modifier.padding(vertical = 4.dp)) {
        Text(label, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
            Box(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 10.dp)
                    .height(10.dp)
                    .clip(CircleShape)
                    .background(Brush.horizontalGradient(track)),
            )
            Slider(
                value = value,
                onValueChange = onChange,
                valueRange = range,
                colors = SliderDefaults.colors(
                    activeTrackColor = Color.Transparent,
                    inactiveTrackColor = Color.Transparent,
                    activeTickColor = Color.Transparent,
                    inactiveTickColor = Color.Transparent,
                ),
            )
        }
    }
}

private fun hex(argb: Int): String = "#%06X".format(argb and 0xFFFFFF)

/** "#3D63C6" or "3d63c6" as an opaque ARGB; null when it is not six hex digits. */
internal fun parseHex(text: String): Int? {
    val digits = text.trim().removePrefix("#")
    if (digits.length != 6 || !digits.all { it in "0123456789abcdefABCDEF" }) return null
    val rgb = digits.toIntOrNull(16) ?: return null
    return rgb or (0xFF shl 24)
}
