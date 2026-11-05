@file:OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)

package ir.behinlabs.cadviewer

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/**
 * The layers: their groups by prefix (a tap turns a group on or off, a long
 * press shows only it), the drawing's saved layer states, a search, and a
 * row per layer.
 */
@Composable
internal fun LayersSheet(state: AppState) {
    var query by remember { mutableStateOf("") }
    // The layers whose name has the text (any case), with their index.
    val shown = remember(state.layers, query) {
        val q = query.trim()
        state.layers.withIndex().filter { q.isEmpty() || it.value.name.contains(q, ignoreCase = true) }
    }
    // Names change only with the drawing; visibility on every toggle.
    val names = remember(state.layers.map { it.name }) { state.layers.map { it.name } }
    val groups = remember(names) { layerGroups(names) }
    val visible = state.layers.map { it.visible }
    val filtered = query.isNotBlank()
    var saving by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf<LayerState?>(null) }

    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        Row(
            Modifier
                .fillMaxWidth()
                .padding(start = 24.dp, end = 8.dp, top = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(stringResource(R.string.layers_title), style = MaterialTheme.typography.headlineSmall)
                Text(
                    if (filtered) {
                        stringResource(R.string.layers_match, shown.size, state.layers.size, shown.count { it.value.visible })
                    } else {
                        stringResource(R.string.layers_shown, visible.count { it }, state.layers.size)
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            // With a search, the buttons act on the layers found only.
            TextButton({ state.actions.setLayers(shown.map { it.index }, true) }) { Text(stringResource(R.string.all)) }
            TextButton({ state.actions.setLayers(shown.map { it.index }, false) }) { Text(stringResource(R.string.none)) }
        }

        // Groups and states act on every layer, so they make way for a search.
        if (!filtered) {
            if (groups.isNotEmpty()) {
                SectionLabel(stringResource(R.string.layer_groups), stringResource(R.string.layer_groups_hint))
                ChipRow {
                    items(groups, key = { it.key }) { g ->
                        val v = g.visibility(visible)
                        GroupChip(
                            label = g.key,
                            count = g.indices.size,
                            visibility = v,
                            description = stringResource(
                                R.string.layer_group_state,
                                g.key,
                                g.indices.count { visible.getOrElse(it) { false } },
                                g.indices.size,
                            ),
                            onClick = { state.actions.setLayers(g.indices, groupTapTurnsOn(v)) },
                            onLongClick = {
                                val (on, off) = onlyGroup(g, names.size)
                                state.actions.setLayerVisibility(on, off)
                            },
                        )
                    }
                }
            }
            SectionLabel(stringResource(R.string.layer_states), null)
            ChipRow {
                items(state.layerStates, key = { it.name }) { s ->
                    StateChip(
                        s.name,
                        onClick = { state.actions.restoreLayerState(s) },
                        onLongClick = { deleting = s },
                    )
                }
                item(key = "save") {
                    StateChip("+ " + stringResource(R.string.layer_state_save), onClick = { saving = true })
                }
            }
        }

        SearchField(
            query,
            { query = it },
            Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 6.dp),
        )
        if (shown.isEmpty()) {
            Text(
                stringResource(R.string.no_layer_matches),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 24.dp, vertical = 12.dp),
            )
        }
        LazyColumn(Modifier.heightIn(max = 460.dp)) {
            items(shown, key = { it.index }) { (i, layer) ->
                ListItem(
                    headlineContent = {
                        Text(layer.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    },
                    // The layer's own colour, as the drawing draws it.
                    leadingContent = {
                        Box(
                            Modifier
                                .size(18.dp)
                                .clip(CircleShape)
                                .background(Color((0xFF000000u or layer.color).toInt())),
                        )
                    },
                    trailingContent = {
                        Checkbox(
                            checked = layer.visible,
                            onCheckedChange = { on -> state.actions.setLayer(i.toUInt(), on) },
                        )
                    },
                    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                )
            }
        }
        Spacer(Modifier.height(24.dp))
    }

    if (saving) {
        SaveLayerStateDialog(
            taken = state.layerStates.map { it.name },
            onSave = { name ->
                saving = false
                state.actions.saveLayerState(name)
            },
            onDismiss = { saving = false },
        )
    }
    deleting?.let { s ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text(stringResource(R.string.layer_state_delete, s.name)) },
            confirmButton = {
                TextButton({
                    deleting = null
                    state.actions.deleteLayerState(s.name)
                }) { Text(stringResource(R.string.delete)) }
            },
            dismissButton = { TextButton({ deleting = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

@Composable
private fun SectionLabel(title: String, hint: String?) {
    Row(
        Modifier.fillMaxWidth().padding(start = 24.dp, end = 24.dp, top = 8.dp),
        verticalAlignment = Alignment.Bottom,
    ) {
        Text(title, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
        if (hint != null) {
            Spacer(Modifier.width(8.dp))
            Text(
                hint,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun ChipRow(content: androidx.compose.foundation.lazy.LazyListScope.() -> Unit) {
    LazyRow(
        Modifier.fillMaxWidth().padding(vertical = 6.dp),
        contentPadding = PaddingValues(horizontal = 24.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        content = content,
    )
}

/**
 * A group's chip: filled when all of it is on, outlined with a dash when
 * part is, plain when none. Takes a long press, which a FilterChip does not.
 */
@Composable
private fun GroupChip(
    label: String,
    count: Int,
    visibility: GroupVisibility,
    description: String,
    onClick: () -> Unit,
    onLongClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val haptics = LocalHapticFeedback.current
    val shape = RoundedCornerShape(8.dp)
    val (container, content) = when (visibility) {
        GroupVisibility.All -> colors.secondaryContainer to colors.onSecondaryContainer
        GroupVisibility.Some -> colors.surfaceContainerHigh to colors.onSurface
        GroupVisibility.None -> Color.Transparent to colors.onSurfaceVariant
    }
    Row(
        Modifier
            .height(32.dp)
            .clip(shape)
            .background(container)
            .border(1.dp, if (visibility == GroupVisibility.All) Color.Transparent else colors.outlineVariant, shape)
            .combinedClickable(
                onClick = onClick,
                onLongClick = {
                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                    onLongClick()
                },
            )
            .semantics { contentDescription = description }
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        when (visibility) {
            GroupVisibility.All -> Icon(AppIcons.Check, null, Modifier.size(16.dp), tint = content)
            GroupVisibility.Some -> Box(Modifier.width(10.dp).height(2.dp).background(content))
            GroupVisibility.None -> Icon(AppIcons.Hide, null, Modifier.size(16.dp), tint = content)
        }
        Spacer(Modifier.width(6.dp))
        Text(label, style = MaterialTheme.typography.labelLarge, color = content, maxLines = 1)
        Spacer(Modifier.width(4.dp))
        Text(count.toString(), style = MaterialTheme.typography.labelSmall, color = content.copy(alpha = 0.7f))
    }
}

@Composable
private fun StateChip(label: String, onClick: () -> Unit, onLongClick: (() -> Unit)? = null) {
    val colors = MaterialTheme.colorScheme
    val haptics = LocalHapticFeedback.current
    val shape = RoundedCornerShape(8.dp)
    Box(
        Modifier
            .height(32.dp)
            .clip(shape)
            .border(1.dp, colors.outlineVariant, shape)
            .combinedClickable(
                onClick = onClick,
                onLongClick = onLongClick?.let { f ->
                    {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        f()
                    }
                },
            )
            .padding(horizontal = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, style = MaterialTheme.typography.labelLarge, color = colors.onSurface, maxLines = 1)
    }
}

/** Asks for a state's name; a name already used replaces that state (said under the field). */
@Composable
private fun SaveLayerStateDialog(taken: List<String>, onSave: (String) -> Unit, onDismiss: () -> Unit) {
    var name by remember { mutableStateOf("") }
    val trimmed = name.trim()
    val replaces = taken.any { it.equals(trimmed, ignoreCase = true) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.layer_state_save)) },
        text = {
            OutlinedTextField(
                value = name,
                onValueChange = { name = it.replace('\n', ' ').replace('\t', ' ') },
                singleLine = true,
                label = { Text(stringResource(R.string.layer_state_name)) },
                supportingText = if (replaces) {
                    { Text(stringResource(R.string.layer_state_replaces)) }
                } else {
                    null
                },
            )
        },
        confirmButton = {
            TextButton({ onSave(trimmed) }, enabled = trimmed.isNotEmpty()) { Text(stringResource(R.string.save)) }
        },
        dismissButton = { TextButton(onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}
