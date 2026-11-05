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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp

/** The credit the map's source asks to be shown. */
@Composable
internal fun basemapAttribution(prefs: BasemapPrefs): String = when (prefs.provider) {
    BasemapProvider.Osm -> stringResource(R.string.basemap_attribution_osm)
    BasemapProvider.GoogleSatellite, BasemapProvider.GoogleHybrid -> stringResource(R.string.basemap_attribution_google)
    BasemapProvider.Custom -> stringResource(R.string.basemap_attribution_custom)
}

/** A source's name as the sheet shows it (the brands' names are not translated). */
@Composable
private fun basemapProviderName(p: BasemapProvider): String = when (p) {
    BasemapProvider.Osm -> stringResource(R.string.basemap_osm)
    BasemapProvider.GoogleSatellite -> stringResource(R.string.basemap_google_satellite)
    BasemapProvider.GoogleHybrid -> stringResource(R.string.basemap_google_hybrid)
    BasemapProvider.Custom -> stringResource(R.string.basemap_custom)
}

/** The map under the drawing: on or off, its source and opacity, and keeping the area offline. */
@Composable
fun BasemapSheet(state: AppState) {
    val prefs = state.settings.basemap
    val set = { p: BasemapPrefs -> state.actions.updateSettings(state.settings.copy(basemap = p)) }
    val placed = state.georef?.hasCrs() == true
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        Column(Modifier.padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(stringResource(R.string.tool_basemap), style = MaterialTheme.typography.headlineSmall)
            SwitchRow(
                AppIcons.Map, stringResource(R.string.basemap_show),
                stringResource(if (placed) R.string.basemap_hint else R.string.basemap_needs_crs),
                state.basemapOn && placed,
            ) { if (placed) state.actions.setBasemapOn(it) }

            Text(stringResource(R.string.basemap_source), style = MaterialTheme.typography.titleMedium)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (p in BasemapProvider.entries) {
                    FilterChip(
                        selected = prefs.provider == p,
                        onClick = { set(prefs.copy(provider = p)) },
                        label = { Text(basemapProviderName(p)) },
                    )
                }
            }
            if (prefs.provider == BasemapProvider.Custom) {
                OutlinedTextField(
                    prefs.customTemplate, { set(prefs.copy(customTemplate = it)) },
                    label = { Text(stringResource(R.string.basemap_url)) },
                    supportingText = {
                        Text(stringResource(if (prefs.template() == null) R.string.basemap_url_invalid else R.string.basemap_url_hint))
                    },
                    isError = prefs.customTemplate.isNotBlank() && prefs.template() == null,
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                    modifier = Modifier.fillMaxWidth(),
                )
            }

            Text(stringResource(R.string.basemap_opacity), style = MaterialTheme.typography.titleMedium)
            Slider(
                value = prefs.coercedOpacity(),
                onValueChange = { set(prefs.copy(opacity = it)) },
                valueRange = BasemapPrefs.MIN_OPACITY..1f,
            )

            OutlinedButton(
                onClick = { state.actions.cacheBasemapArea() },
                enabled = placed && state.basemapOn && prefs.template() != null,
                modifier = Modifier.fillMaxWidth(),
            ) { Text(stringResource(R.string.basemap_cache)) }
            Text(
                stringResource(R.string.basemap_policy),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Text(
                basemapAttribution(prefs),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Spacer(Modifier.height(24.dp))
    }
}
