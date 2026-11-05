package ir.behinlabs.cadviewer

import androidx.annotation.StringRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** The bar's height above the navigation bar: what floating controls keep clear of. */
val ToolBarHeight = 64.dp

@get:StringRes
internal val ToolCategory.label: Int
    get() = when (this) {
        ToolCategory.Measure -> R.string.tools_measure
        ToolCategory.Survey -> R.string.tools_survey
        ToolCategory.View -> R.string.tools_view
        ToolCategory.Select -> R.string.tools_select
        ToolCategory.File -> R.string.tools_file
    }

internal val ToolCategory.icon: ImageVector
    get() = when (this) {
        ToolCategory.Measure -> AppIcons.Measure
        ToolCategory.Survey -> AppIcons.Globe
        ToolCategory.View -> AppIcons.ShowAll
        ToolCategory.Select -> AppIcons.Isolate
        ToolCategory.File -> AppIcons.Save
    }

@get:StringRes
internal val ToolId.label: Int
    get() = when (this) {
        ToolId.Distance -> R.string.tool_distance
        ToolId.Area -> R.string.tool_area
        ToolId.Angle -> R.string.tool_angle
        ToolId.IdPoint -> R.string.id_point
        ToolId.Snaps -> R.string.snaps
        ToolId.CoordinateSystem -> R.string.coordinate_system
        ToolId.Position -> R.string.tool_position
        ToolId.Follow -> R.string.tool_follow
        ToolId.HeadingUp -> R.string.tool_heading_up
        ToolId.Stakeout -> R.string.tool_stakeout
        ToolId.RecordPoint -> R.string.tool_record_point
        ToolId.Points -> R.string.tool_points
        ToolId.Basemap -> R.string.tool_basemap
        ToolId.Layers -> R.string.layers
        ToolId.Layouts -> R.string.layouts
        ToolId.Section -> R.string.section
        ToolId.Wireframe -> R.string.wireframe
        ToolId.Deselect -> R.string.deselect
        ToolId.SelectionInfo -> R.string.details
        ToolId.Isolate -> R.string.isolate
        ToolId.Hide -> R.string.hide
        ToolId.ShowAll -> R.string.show_all
        ToolId.OpenFile -> R.string.open
        ToolId.CloseFile -> R.string.close_drawing
        ToolId.DrawingInfo -> R.string.drawing_details
        ToolId.SaveAs -> R.string.save_as
    }

internal val ToolId.icon: ImageVector
    get() = when (this) {
        ToolId.Distance -> AppIcons.Measure
        ToolId.Area -> AppIcons.Polygon
        ToolId.Angle -> AppIcons.Angle
        ToolId.IdPoint -> AppIcons.MyLocation
        ToolId.Snaps -> AppIcons.Magnet
        ToolId.CoordinateSystem -> AppIcons.Globe
        ToolId.Position -> AppIcons.Navigation
        ToolId.Follow -> AppIcons.NearMe
        ToolId.HeadingUp -> AppIcons.Explore
        ToolId.Stakeout -> AppIcons.Flag
        ToolId.RecordPoint -> AppIcons.AddLocation
        ToolId.Points -> AppIcons.Place
        ToolId.Basemap -> AppIcons.Map
        ToolId.Layers -> AppIcons.Layers
        ToolId.Layouts -> AppIcons.Layout
        ToolId.Section -> AppIcons.Section
        ToolId.Wireframe -> AppIcons.Cube
        ToolId.Deselect -> AppIcons.Close
        ToolId.SelectionInfo -> AppIcons.Info
        ToolId.Isolate -> AppIcons.Isolate
        ToolId.Hide -> AppIcons.Hide
        ToolId.ShowAll -> AppIcons.ShowAll
        ToolId.OpenFile -> AppIcons.Open
        ToolId.CloseFile -> AppIcons.Close
        ToolId.DrawingInfo -> AppIcons.Description
        ToolId.SaveAs -> AppIcons.Save
    }

internal fun AppState.toolContext() = ToolContext(
    ready = hasDrawing && !unloading,
    is3d = is3d,
    gpu = gpu,
    measuring = measuring,
    measuringArea = measureMode == MeasureMode.Area,
    measuringAngle = measureMode == MeasureMode.Angle,
    identifying = identifying,
    wireframe = wireframe,
    isolated = isolated,
    hasSelection = selection != null,
    positionOn = position.on,
    located = position.here != null,
    following = position.follow,
    headingUp = position.headingUp,
    stakingOut = stakeout != null,
    model = layout == 0u,
    hasPoints = pointCount > 0u,
    basemapOn = basemapOn,
    placed = georef?.hasCrs() == true,
)

/**
 * The tools along the bottom: a row of categories; a tap on one opens its
 * tools in a panel above the row, a tap on a tool runs it and closes the
 * panel (a mode it turned on shows as a dot on its category).
 */
@Composable
fun ToolBar(state: AppState, modifier: Modifier = Modifier) {
    val tools = toolStates(state.toolContext())
    val cats = categories(tools)
    var open by rememberSaveable { mutableStateOf<ToolCategory?>(null) }
    // The panel keeps showing the category it had while it animates out.
    var shown by remember { mutableStateOf(open) }
    if (open != null) shown = open
    val colors = MaterialTheme.colorScheme
    Column(modifier.fillMaxWidth()) {
        AnimatedVisibility(
            visible = open != null,
            enter = expandVertically(spring(stiffness = Spring.StiffnessMediumLow), expandFrom = Alignment.Bottom) + fadeIn(),
            exit = shrinkVertically(shrinkTowards = Alignment.Bottom) + fadeOut(),
        ) {
            val cat = shown
            if (cat != null) {
                ToolPanel(tools.filter { it.id.category == cat }) { id ->
                    open = null
                    state.actions.run(id)
                }
            }
        }
        Surface(color = colors.surfaceContainer.copy(alpha = 0.96f), tonalElevation = 3.dp) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .height(ToolBarHeight)
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                for (c in cats) {
                    CategoryTab(c, selected = open == c, active = c.hasActive(tools)) {
                        open = if (open == c) null else c
                    }
                }
            }
        }
    }
}

@Composable
private fun CategoryTab(cat: ToolCategory, selected: Boolean, active: Boolean, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val tint = if (selected) colors.primary else colors.onSurfaceVariant
    Column(
        Modifier
            .width(76.dp)
            .clip(RoundedCornerShape(12.dp))
            .selectable(selected, role = Role.Tab, onClick = onClick)
            .padding(vertical = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box {
            Icon(cat.icon, null, Modifier.size(24.dp), tint = tint)
            if (active) {
                Box(
                    Modifier
                        .align(Alignment.TopEnd)
                        .size(7.dp)
                        .clip(CircleShape)
                        .background(colors.tertiary),
                )
            }
        }
        Spacer(Modifier.height(2.dp))
        Text(
            stringResource(cat.label),
            style = MaterialTheme.typography.labelMedium,
            color = tint,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        // The open category's underline.
        Box(
            Modifier
                .padding(top = 3.dp)
                .size(width = 24.dp, height = 3.dp)
                .clip(CircleShape)
                .background(if (selected) colors.primary else colors.surfaceContainer.copy(alpha = 0f)),
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ToolPanel(tools: List<ToolState>, onTool: (ToolId) -> Unit) {
    val colors = MaterialTheme.colorScheme
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = colors.surfaceContainerHigh,
        tonalElevation = 4.dp,
        shadowElevation = 6.dp,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp),
    ) {
        FlowRow(
            Modifier.padding(8.dp),
            horizontalArrangement = Arrangement.Start,
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            for (t in tools) ToolButton(t) { onTool(t.id) }
        }
    }
}

@Composable
private fun ToolButton(t: ToolState, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val on = t.active == true
    Column(
        Modifier
            .width(80.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(if (on) colors.primaryContainer else colors.surfaceContainerHigh.copy(alpha = 0f))
            .selectable(on, enabled = t.enabled, role = if (t.active != null) Role.Checkbox else Role.Button, onClick = onClick)
            .alpha(if (t.enabled) 1f else 0.38f)
            .padding(vertical = 10.dp, horizontal = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(t.id.icon, null, Modifier.size(24.dp), tint = if (on) colors.onPrimaryContainer else colors.onSurface)
        Spacer(Modifier.height(6.dp))
        Text(
            stringResource(t.id.label),
            style = MaterialTheme.typography.labelSmall,
            color = if (on) colors.onPrimaryContainer else colors.onSurface,
            textAlign = TextAlign.Center,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
