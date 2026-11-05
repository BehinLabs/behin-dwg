@file:OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)

package ir.behinlabs.cadviewer

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.dwg_android.resolveCrs

/** Parses a decimal the user typed (a comma is a decimal point too); null if it is not one. */
internal fun parseDecimal(text: String): Double? =
    text.trim().replace(',', '.').toDoubleOrNull()?.takeIf { it.isFinite() }

/**
 * Where the drawing is: what the drawing says, the coordinate system the
 * user picks over it, the drawing's units, and a ground → grid factor.
 */
@Composable
fun GeoSheet(state: AppState) {
    val info = state.geoInfo
    val saved = state.drawingGeo
    var crs by remember { mutableStateOf(saved.crs.orEmpty()) }
    var unit by remember { mutableStateOf(saved.unit) }
    var factor by remember { mutableStateOf(saved.groundFactor.toString()) }
    var baseX by remember { mutableStateOf(saved.baseX.toString()) }
    var baseY by remember { mutableStateOf(saved.baseY.toString()) }
    // Checked as typed: resolving is a string match, no projection.
    val resolved = remember(crs) { crs.takeIf { it.isNotBlank() }?.let { runCatching { resolveCrs(it) }.getOrNull() } }
    val factorValue = parseDecimal(factor)?.takeIf { it > 0 }
    val baseXValue = parseDecimal(baseX)
    val baseYValue = parseDecimal(baseY)
    val valid = (crs.isBlank() || resolved != null) && factorValue != null && baseXValue != null && baseYValue != null
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        Text(
            stringResource(R.string.coordinate_system),
            style = MaterialTheme.typography.headlineSmall,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 10.dp),
        )
        Column(
            Modifier.padding(horizontal = 24.dp).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                when {
                    info == null || info.kind.isEmpty() -> stringResource(R.string.geo_none)
                    info.crs != null -> stringResource(R.string.geo_from_drawing, info.crs!!)
                    info.csText.isNotEmpty() -> stringResource(R.string.geo_from_drawing_unknown, info.csText.take(60))
                    else -> stringResource(R.string.geo_from_drawing, info.kind)
                },
                style = MaterialTheme.typography.bodyMedium,
                color = muted,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
            OutlinedTextField(
                value = crs,
                onValueChange = { crs = it },
                label = { Text(stringResource(R.string.geo_crs_label)) },
                placeholder = { Text(stringResource(R.string.geo_crs_hint)) },
                supportingText = {
                    Text(
                        when {
                            crs.isBlank() -> stringResource(R.string.geo_crs_blank)
                            resolved != null -> stringResource(R.string.geo_crs_ok, resolved)
                            else -> stringResource(R.string.geo_crs_unknown)
                        },
                    )
                },
                isError = crs.isNotBlank() && resolved == null,
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            RecentCrsChips(state.recentCrs, selected = resolved, onPick = { crs = it })
            Column {
                Text(stringResource(R.string.geo_units), style = MaterialTheme.typography.labelLarge)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(
                        selected = unit == null,
                        onClick = { unit = null },
                        label = {
                            Text(
                                info?.unitName?.takeIf { it.isNotEmpty() }
                                    ?.let { stringResource(R.string.geo_units_drawing, it) }
                                    ?: stringResource(R.string.geo_units_unitless),
                            )
                        },
                    )
                    for (u in DrawingUnit.entries) {
                        FilterChip(selected = unit == u, onClick = { unit = u }, label = { Text(u.symbol) })
                    }
                }
            }
            Text(stringResource(R.string.geo_ground), style = MaterialTheme.typography.labelLarge)
            OutlinedTextField(
                value = factor,
                onValueChange = { factor = it },
                label = { Text(stringResource(R.string.geo_factor)) },
                isError = factorValue == null,
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                modifier = Modifier.fillMaxWidth(),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedTextField(
                    value = baseX,
                    onValueChange = { baseX = it },
                    label = { Text(stringResource(R.string.geo_base_x)) },
                    isError = baseXValue == null,
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                    modifier = Modifier.weight(1f),
                )
                OutlinedTextField(
                    value = baseY,
                    onValueChange = { baseY = it },
                    label = { Text(stringResource(R.string.geo_base_y)) },
                    isError = baseYValue == null,
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                    modifier = Modifier.weight(1f),
                )
            }
            Text(stringResource(R.string.geo_ground_hint), style = MaterialTheme.typography.bodySmall, color = muted)
            state.georefError?.let {
                Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
            }
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                TextButton({
                    crs = ""
                    unit = null
                    factor = "1.0"
                    baseX = "0.0"
                    baseY = "0.0"
                }) { Text(stringResource(R.string.reset)) }
                Spacer(Modifier.weight(1f))
                Button(
                    enabled = valid,
                    onClick = {
                        state.actions.setDrawingGeo(
                            DrawingGeo(
                                crs = crs.trim().takeIf { it.isNotEmpty() },
                                unit = unit,
                                groundFactor = factorValue ?: 1.0,
                                baseX = baseXValue ?: 0.0,
                                baseY = baseYValue ?: 0.0,
                            ),
                        )
                    },
                ) { Text(stringResource(R.string.apply)) }
            }
        }
        Spacer(Modifier.height(24.dp))
    }
}

/**
 * The coordinate systems applied lately, as small chips; tapping one fills
 * the field. The one the field names ([selected], canonical) is checked.
 */
@Composable
private fun RecentCrsChips(recent: List<String>, selected: String?, onPick: (String) -> Unit) {
    if (recent.isEmpty()) return
    Column {
        Text(
            stringResource(R.string.geo_crs_recent),
            style = MaterialTheme.typography.labelMedium,
            modifier = Modifier.padding(bottom = 4.dp),
        )
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for (code in recent) {
                FilterChip(
                    selected = code == selected,
                    onClick = { onPick(code) },
                    label = {
                        Text(
                            code,
                            style = MaterialTheme.typography.labelSmall,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    // A PROJ string can be long: it is cut, the field shows it whole.
                    modifier = Modifier.height(28.dp).widthIn(max = 200.dp),
                )
            }
        }
    }
}
