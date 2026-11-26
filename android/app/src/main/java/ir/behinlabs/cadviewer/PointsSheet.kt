@file:OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)

package ir.behinlabs.cadviewer

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import uniffi.dwg_android.PointColumns
import uniffi.dwg_android.PointInfo

/** The key of a result row: lazy list keys must fit a Bundle, and a `ULong` does not. */
internal fun PointInfo.listKey(): String = handle.toString()

/** One line describing a point: number, code and description, whichever it has. */
internal fun PointInfo.summary(): String =
    listOf(number, code, description).filter { it.isNotBlank() }.joinToString("  ·  ").ifEmpty { block.ifEmpty { layer } }

/** The survey points: search by number, code or text (a tap zooms there), and export to CSV. */
@Composable
fun PointsSheet(state: AppState) {
    var query by rememberSaveable { mutableStateOf("") }
    var hits by remember { mutableStateOf<List<PointInfo>>(emptyList()) }
    var export by remember { mutableStateOf(PointsExport()) }
    val units = effectiveUnits(state.geoInfo, state.drawingGeo)
    val display = state.settings.coordinates
    val hasSelection = state.selection != null

    LaunchedEffect(query) {
        val q = query
        if (q.isBlank()) hits = emptyList() else state.actions.searchPoints(q) { if (query == q) hits = it }
    }
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        Column(Modifier.padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(stringResource(R.string.tool_points), style = MaterialTheme.typography.headlineSmall)
            Text(
                stringResource(R.string.points_count, state.pointCount.toInt()),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (state.pointCount > 0u) {
                OutlinedTextField(
                    query, { query = it },
                    label = { Text(stringResource(R.string.points_search_hint)) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    modifier = Modifier.fillMaxWidth(),
                )
                if (query.isNotBlank()) {
                    if (hits.isEmpty()) {
                        Text(stringResource(R.string.points_none), color = MaterialTheme.colorScheme.onSurfaceVariant)
                    } else {
                        LazyColumn(Modifier.heightIn(max = 240.dp)) {
                            items(hits, key = { it.listKey() }) { p ->
                                Column(Modifier.fillMaxWidth().clickable { state.actions.goToPoint(p.handle) }.padding(vertical = 8.dp)) {
                                    Text(ltr(p.summary()), style = MaterialTheme.typography.bodyLarge)
                                    Text(
                                        ltr(formatPoint(p.x, p.y, p.z, units, display, geographic = false)),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                    }
                }
            }

            Text(stringResource(R.string.points_import), style = MaterialTheme.typography.titleMedium)
            if (state.imported.isNotEmpty()) {
                Text(
                    stringResource(R.string.points_imported_count, state.imported.size),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.End),
            ) {
                if (state.imported.isNotEmpty()) {
                    OutlinedButton(onClick = { state.actions.clearImported() }) {
                        Text(stringResource(R.string.points_import_clear))
                    }
                }
                Button(onClick = { state.actions.importPoints() }) {
                    Text(stringResource(R.string.points_import_pick))
                }
            }

            if (state.pointCount > 0u) {
                Text(stringResource(R.string.points_export), style = MaterialTheme.typography.titleMedium)
                Chips(
                    PointsScope.entries.filter { it != PointsScope.Selected || hasSelection },
                    export.scope,
                    { when (it) {
                        PointsScope.All -> stringResource(R.string.points_scope_all)
                        PointsScope.VisibleLayers -> stringResource(R.string.points_scope_visible)
                        PointsScope.Selected -> stringResource(R.string.points_scope_selected)
                    } },
                ) { export = export.copy(scope = it) }
                Chips(PointColumns.entries, export.columns, { columnsLabel(it) }) { export = export.copy(columns = it) }
                Chips(
                    Delimiter.entries, export.delimiter,
                    { when (it) {
                        Delimiter.Comma -> ","
                        Delimiter.Semicolon -> ";"
                        Delimiter.Tab -> stringResource(R.string.delimiter_tab)
                    } },
                ) { export = export.copy(delimiter = it) }
                FilterChip(
                    selected = export.header,
                    onClick = { export = export.copy(header = !export.header) },
                    label = { Text(stringResource(R.string.points_header)) },
                )
                Button(
                    onClick = { state.actions.exportPoints(export) },
                    modifier = Modifier.align(Alignment.End),
                ) { Text(stringResource(R.string.points_save_csv)) }
            }
        }
        Spacer(Modifier.height(24.dp))
    }
}

/** The column order as surveyors write it (letters, not translated). */
private fun columnsLabel(c: PointColumns): String = when (c) {
    PointColumns.PNEZD -> "PNEZD"
    PointColumns.PENZD -> "PENZD"
    PointColumns.FULL -> "PNEZD+"
}

@Composable
private fun <T> Chips(options: List<T>, selected: T, label: @Composable (T) -> String, onPick: (T) -> Unit) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        for (o in options) {
            FilterChip(selected = o == selected, onClick = { onPick(o) }, label = { Text(label(o)) })
        }
    }
}
