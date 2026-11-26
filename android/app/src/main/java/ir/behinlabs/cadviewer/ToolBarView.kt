package ir.behinlabs.cadviewer

import androidx.annotation.StringRes
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedContentTransitionScope
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.AnimatedVisibilityScope
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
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
        ToolId.Search -> R.string.tool_search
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
        ToolId.Search -> AppIcons.Search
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
)

/** The widest the tool panel grows on a tablet or in landscape. */
private val ToolPanelMaxWidth = 560.dp

/** A tab's width while the categories do not fit and the row scrolls. */
private val ScrollTabWidth = 72.dp

/** The motion shared by the bar: quick, slightly soft, no bounce. */
private fun <T> barSpring() = spring<T>(stiffness = Spring.StiffnessMediumLow)

/**
 * The tools along the bottom: a row of categories; a tap on one opens its
 * tools in a panel above the row, a tap on a tool runs it and closes the
 * panel (a mode it turned on shows as a dot on its category). The tabs share
 * the width evenly (scrolling only when they do not fit), the panel's grid
 * takes as many balanced columns as the width allows, and switching category
 * slides the tools towards the tab that was tapped while the panel resizes.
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
    Column(modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        AnimatedVisibility(
            visible = open != null,
            enter = expandVertically(barSpring(), expandFrom = Alignment.Bottom) + fadeIn(),
            exit = shrinkVertically(shrinkTowards = Alignment.Bottom) + fadeOut(),
        ) {
            val cat = shown
            if (cat != null) {
                ToolPanel(cat, tools) { id ->
                    open = null
                    state.actions.run(id)
                }
            }
        }
        Surface(color = colors.surfaceContainer.copy(alpha = 0.96f), tonalElevation = 3.dp) {
            BoxWithConstraints(
                Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .height(ToolBarHeight)
                    .padding(horizontal = 4.dp),
            ) {
                val tab = categoryTabWidth(cats.size, maxWidth.value)?.dp
                Row(
                    Modifier
                        .fillMaxSize()
                        .then(if (tab == null) Modifier.horizontalScroll(rememberScrollState()) else Modifier),
                    horizontalArrangement = if (tab == null) Arrangement.Start else Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    for (c in cats) {
                        CategoryTab(c, tab ?: ScrollTabWidth, selected = open == c, active = c.hasActive(tools)) {
                            open = if (open == c) null else c
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun CategoryTab(cat: ToolCategory, width: Dp, selected: Boolean, active: Boolean, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val tint by animateColorAsState(if (selected) colors.primary else colors.onSurfaceVariant, label = "tab tint")
    val underline by animateDpAsState(if (selected) 24.dp else 0.dp, barSpring(), label = "tab underline")
    val lift by animateFloatAsState(if (selected) 1.12f else 1f, barSpring(), label = "tab icon")
    val dot by animateFloatAsState(if (active) 1f else 0f, barSpring(), label = "tab dot")
    Column(
        Modifier
            .width(width)
            .clip(RoundedCornerShape(12.dp))
            .selectable(selected, role = Role.Tab, onClick = onClick)
            .padding(vertical = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(Modifier.graphicsLayer { scaleX = lift; scaleY = lift }) {
            Icon(cat.icon, null, Modifier.size(24.dp), tint = tint)
            Box(
                Modifier
                    .align(Alignment.TopEnd)
                    .size(7.dp)
                    .graphicsLayer { scaleX = dot; scaleY = dot; alpha = dot }
                    .clip(CircleShape)
                    .background(colors.tertiary),
            )
        }
        Spacer(Modifier.height(2.dp))
        Text(
            stringResource(cat.label),
            style = MaterialTheme.typography.labelMedium,
            color = tint,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = 2.dp),
        )
        // The open category's underline, growing from the centre.
        Box(
            Modifier
                .padding(top = 3.dp)
                .size(width = underline, height = 3.dp)
                .clip(CircleShape)
                .background(colors.primary),
        )
    }
}

/** The open category's tools; a switch slides the old ones out towards the side away from the new tab. */
@Composable
private fun ToolPanel(cat: ToolCategory, tools: List<ToolState>, onTool: (ToolId) -> Unit) {
    val colors = MaterialTheme.colorScheme
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = colors.surfaceContainerHigh,
        tonalElevation = 4.dp,
        shadowElevation = 6.dp,
        modifier = Modifier
            .widthIn(max = ToolPanelMaxWidth)
            .fillMaxWidth()
            .padding(horizontal = 8.dp, vertical = 6.dp),
    ) {
        AnimatedContent(
            targetState = cat,
            transitionSpec = { categorySwitch() },
            contentAlignment = Alignment.BottomCenter,
            label = "tool panel",
        ) { c ->
            ToolGrid(tools.filter { it.id.category == c }, onTool)
        }
    }
}

private fun AnimatedContentTransitionScope<ToolCategory>.categorySwitch(): ContentTransform {
    // The tools come in from the side of the tab tapped.
    val dir = if (targetState.ordinal > initialState.ordinal) 1 else -1
    val slide = barSpring<IntOffset>()
    return (slideInHorizontally(slide) { dir * it / 4 } + fadeIn(tween(180, delayMillis = 60)))
        .togetherWith(slideOutHorizontally(slide) { -dir * it / 4 } + fadeOut(tween(120)))
        .using(SizeTransform(clip = true) { _, _ -> barSpring() })
}

/** The tools in balanced rows of equal cells; a short last row is centred. */
@Composable
private fun AnimatedVisibilityScope.ToolGrid(tools: List<ToolState>, onTool: (ToolId) -> Unit) {
    BoxWithConstraints(Modifier.fillMaxWidth().padding(8.dp)) {
        val cols = panelColumns(tools.size, maxWidth.value)
        val cell = maxWidth / cols
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            tools.chunked(cols).forEachIndexed { r, row ->
                Row(
                    Modifier.fillMaxWidth().height(IntrinsicSize.Min),
                    horizontalArrangement = Arrangement.Center,
                ) {
                    row.forEachIndexed { i, t ->
                        // A light stagger, in reading order, as the tools arrive.
                        val order = r * cols + i
                        ToolButton(
                            t,
                            Modifier
                                .width(cell)
                                .fillMaxHeight()
                                .animateEnterExit(
                                    enter = fadeIn(tween(160, delayMillis = 40 + 18 * order.coerceAtMost(8))) +
                                        scaleIn(barSpring(), initialScale = 0.92f),
                                    exit = ExitTransition.None,
                                ),
                        ) { onTool(t.id) }
                    }
                }
            }
        }
    }
}

@Composable
private fun ToolButton(t: ToolState, modifier: Modifier, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val on = t.active == true
    val fill by animateColorAsState(
        if (on) colors.primaryContainer else colors.primaryContainer.copy(alpha = 0f),
        label = "tool fill",
    )
    val ink = if (on) colors.onPrimaryContainer else colors.onSurface
    Column(
        modifier
            .padding(horizontal = 2.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(fill)
            .selectable(on, enabled = t.enabled, role = if (t.active != null) Role.Checkbox else Role.Button, onClick = onClick)
            .alpha(if (t.enabled) 1f else 0.38f)
            .padding(vertical = 10.dp, horizontal = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(t.id.icon, null, Modifier.size(24.dp), tint = ink)
        Spacer(Modifier.height(6.dp))
        Text(
            stringResource(t.id.label),
            style = MaterialTheme.typography.labelSmall,
            color = ink,
            textAlign = TextAlign.Center,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
