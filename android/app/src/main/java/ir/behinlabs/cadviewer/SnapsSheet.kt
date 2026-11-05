@file:OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)

package ir.behinlabs.cadviewer

import androidx.annotation.StringRes
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp

@get:StringRes
val SnapMode.label: Int
    get() = when (this) {
        SnapMode.End -> R.string.snap_end
        SnapMode.Mid -> R.string.snap_mid
        SnapMode.Center -> R.string.snap_center
        SnapMode.Node -> R.string.snap_node
        SnapMode.Insert -> R.string.snap_insert
        SnapMode.Intersection -> R.string.snap_intersection
        SnapMode.Perpendicular -> R.string.snap_perpendicular
        SnapMode.Nearest -> R.string.snap_nearest
    }

/** Which snaps Measure and the ID Point use: one chip each, with its marker. */
@Composable
fun SnapsSheet(state: AppState) {
    val settings = state.settings
    val on = snapModesOf(settings.snapModes)
    val set = { modes: Set<SnapMode> -> state.actions.updateSettings(settings.copy(snapModes = modes.toMask())) }
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        Row(Modifier.fillMaxWidth().padding(start = 24.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.snaps), style = MaterialTheme.typography.headlineSmall, modifier = Modifier.weight(1f))
            TextButton({ set(snapModesOf(SnapMode.defaults)) }) { Text(stringResource(R.string.snaps_defaults)) }
        }
        Column(Modifier.padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (m in SnapMode.entries) {
                    val color = MaterialTheme.colorScheme.onSurface
                    FilterChip(
                        selected = m in on,
                        onClick = { set(if (m in on) on - m else on + m) },
                        label = { Text(stringResource(m.label)) },
                        leadingIcon = {
                            Canvas(Modifier.size(14.dp)) {
                                drawSnapGlyph(m.kind, Offset(size.width / 2, size.height / 2), size.width / 2.4f, color, 1.4.dp.toPx())
                            }
                        },
                    )
                }
            }
            Text(
                stringResource(R.string.snaps_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Spacer(Modifier.height(24.dp))
    }
}
