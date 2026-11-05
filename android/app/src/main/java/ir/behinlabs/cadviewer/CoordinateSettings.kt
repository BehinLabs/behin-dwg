package ir.behinlabs.cadviewer

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp

/** Settings → Coordinates: how the ID Point and Measure write coordinates and lengths. */
@Composable
fun CoordinateSettings(display: CoordinateDisplay, onChange: (CoordinateDisplay) -> Unit) {
    Column(Modifier.padding(vertical = 4.dp)) {
        Choice(
            R.string.coord_order, AxisOrder.entries, display.order,
            { if (it == AxisOrder.EastNorth) stringResource(R.string.order_en) else stringResource(R.string.order_ne) },
        ) { onChange(display.copy(order = it)) }
        Choice(
            R.string.coord_unit, LengthUnit.entries, display.unit,
            { if (it == LengthUnit.Drawing) stringResource(R.string.unit_drawing) else it.symbol() },
        ) { onChange(display.copy(unit = it)) }
        Choice(
            R.string.coord_decimals, (0..CoordinateDisplay.MAX_DECIMALS).toList(), display.decimals,
            { it.toString() },
        ) { onChange(display.copy(decimals = it)) }
        Choice(
            R.string.direction_format, DirectionFormat.entries, display.direction,
            { if (it == DirectionFormat.Bearing) stringResource(R.string.direction_bearing) else stringResource(R.string.direction_azimuth) },
        ) { onChange(display.copy(direction = it)) }
        Choice(
            R.string.latlon_format, LatLonFormat.entries, display.latLon,
            { if (it == LatLonFormat.Dms) stringResource(R.string.latlon_dms) else stringResource(R.string.latlon_decimal) },
        ) { onChange(display.copy(latLon = it)) }
    }
    SwitchRow(
        AppIcons.Globe, stringResource(R.string.show_latlon), stringResource(R.string.show_latlon_hint),
        display.showLatLon,
    ) { onChange(display.copy(showLatLon = it)) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun <T> Choice(
    @StringRes title: Int,
    options: List<T>,
    selected: T,
    label: @Composable (T) -> String,
    onPick: (T) -> Unit,
) {
    Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
        Text(stringResource(title), style = MaterialTheme.typography.labelLarge)
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(top = 6.dp)) {
            options.forEachIndexed { i, o ->
                SegmentedButton(
                    selected = o == selected,
                    onClick = { onPick(o) },
                    shape = SegmentedButtonDefaults.itemShape(i, options.size),
                    icon = {},
                ) { Text(label(o), maxLines = 1) }
            }
        }
    }
}
