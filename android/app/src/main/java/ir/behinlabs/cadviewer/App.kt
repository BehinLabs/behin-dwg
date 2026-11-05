@file:OptIn(ExperimentalMaterial3Api::class)

package ir.behinlabs.cadviewer

import android.view.View
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.SmallFloatingActionButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import kotlin.math.atan2
import kotlin.math.hypot
import uniffi.dwg_android.Angle
import uniffi.dwg_android.Bbox
import uniffi.dwg_android.EntityExtent
import uniffi.dwg_android.PointInfo
import uniffi.dwg_android.EntityField
import uniffi.dwg_android.SnapKind
import uniffi.dwg_android.GeoInfo
import uniffi.dwg_android.Georef
import uniffi.dwg_android.Layer
import uniffi.dwg_android.VersionName
import uniffi.dwg_android.Window

/** A line to show at the bottom: progress ("Opening x…") or an error. */
data class Notice(val text: String, val busy: Boolean = false, val isError: Boolean = false)

enum class Sheet { Layouts, Layers, Section, Details, Info, Export, Geo, Snaps, RecordPoint, Points, Basemap }

/** What Measure measures: a distance between two points, an area of many, or the angle at a vertex between three. */
enum class MeasureMode { Distance, Area, Angle }

/** A file format the drawing can be saved as. */
enum class ExportFormat(
    val key: String,
    val label: String,
    val extension: String,
    val mime: String,
    val versioned: Boolean = false,
    val geo: Boolean = false,
) {
    Dwg("dwg", "DWG", "dwg", "application/octet-stream", versioned = true),
    Dxf("dxf", "DXF", "dxf", "application/dxf", versioned = true),
    DxfBinary("dxf binary", "DXF (binary)", "dxf", "application/dxf", versioned = true),
    Svg("svg", "SVG", "svg", "image/svg+xml"),
    Pdf("pdf", "PDF", "pdf", "application/pdf"),
    Png("png", "PNG", "png", "image/png"),
    GeoJson("geojson", "GeoJSON", "geojson", "application/geo+json", geo = true),
    Kml("kml", "KML", "kml", "application/vnd.google-earth.kml+xml", geo = true),
    Kmz("kmz", "KMZ", "kmz", "application/vnd.google-earth.kmz", geo = true),
}

/** What to write: the format and its options (see `Drawing.export`). */
data class ExportSpec(
    val format: ExportFormat,
    val version: String,
    val paper: String,
    val width: UInt,
    val crs: String,
    /** The picked entity's handle when only it is written. */
    val selection: ULong? = null,
)

/** A section plane: the axis (0 X, 1 Y, 2 Z), its position along it, and
 *  whether the other side is kept. */
data class SectionState(val axis: Int, val at: Double, val flip: Boolean)

/** A point of the measure tool, in the view; `snapped`: it is a vertex of the drawing, not where the finger was. */
data class MeasurePoint(
    val x: Double,
    val y: Double,
    val snapped: Boolean = false,
    /** What it snapped to (the marker's shape). */
    val kind: SnapKind? = null,
    /** Its height, when the entity it snapped to says. */
    val z: Double? = null,
    /** The tap it came from (see [nextTap]): its snap, found later, replaces this point and no other. */
    val tap: Long = 0,
)

/** A picked entity: its handle, the rectangle holding it, and its details
 *  (while they load: null). */
data class SelectionUi(
    val handle: ULong,
    val window: Window?,
    val details: List<EntityField>?,
    /** Its length and area, when it is a curve (while loading or none: null). */
    val extent: EntityExtent? = null,
)

/** What the activity does when the UI asks. */
interface AppActions {
    fun open()
    /** Opens a drawing listed on the welcome screen again. */
    fun openRecent(file: RecentFile)
    /** Stars or unstars a listed drawing. */
    fun toggleFavorite(file: RecentFile)
    /** Takes a drawing off the welcome screen's list. */
    fun forgetRecent(file: RecentFile)
    fun fit()
    fun toggleDark()
    fun toggleGpu()
    fun toggleWireframe()
    /** Stores and applies new [AppSettings] (theme, colours, drawing path). */
    fun updateSettings(settings: AppSettings)
    /** Sets the app's language (null: the system's); the activity restarts (Android 13+). */
    fun chooseLanguage(tag: String?)
    fun showLayouts()
    fun showLayers()
    fun showSection()
    fun showInfo()
    /** Opens the selection's details again (after the sheet was closed). */
    fun showSelectionDetails()
    fun showExport()
    /** The drawing's coordinate system, units and ground factor. */
    fun showGeo()
    /** Keeps and applies where the user says the drawing is. */
    fun setDrawingGeo(geo: DrawingGeo)
    fun toggleIdPoint()
    fun toggleMeasure()
    /** Measure an area: taps add corners. */
    fun toggleArea()
    /** Measure an angle: the first arm's end, the vertex, the second arm's end. */
    fun toggleAngle()
    /** Takes back the last measure point. */
    fun undoMeasure()
    /** The snap modes (see [SnapMode]). */
    fun showSnaps()
    fun clearMeasure()
    /** Shows the device's position on the drawing (asking for the permission first), or stops. */
    fun togglePosition()
    /** Keeps the position in the middle of the view as it moves. */
    fun toggleFollow()
    /** Turns the plan so the way the device faces is up. */
    fun toggleHeadingUp()
    /** Stakeout: a tap chooses the target, and the way to it from the position shows. */
    fun toggleStakeout()
    /** Asks for a number and code to record a point at the position. */
    fun showRecordPoint()
    /** The map under the drawing: its source, opacity and offline cache. */
    fun showBasemap()
    /** Shows or hides the map under the drawing. */
    fun setBasemapOn(on: Boolean)
    /** Keeps the tiles of the screen (and a little deeper) for use offline. */
    fun cacheBasemapArea()
    /** Search the layout's survey points and export them to CSV. */
    fun showPoints()
    /** Finds the points matching a search (off the main thread; the result comes to [onResult]). */
    fun searchPoints(query: String, onResult: (List<PointInfo>) -> Unit)
    /** Zooms to a point and shows its attributes. */
    fun goToPoint(handle: ULong)
    /** Asks where to save, then writes the points as CSV. */
    fun exportPoints(spec: PointsExport)
    /** Records a point at the position to the drawing's points file. */
    fun recordPoint(number: String, code: String)
    fun viewBack()
    fun viewForward()
    fun export(spec: ExportSpec)
    fun chooseLayout(i: UInt)
    fun setLayer(i: UInt, visible: Boolean)
    fun setAllLayers(visible: Boolean)
    fun setLayers(indices: List<Int>, visible: Boolean)
    fun setSection(axis: Int, at: Double, flip: Boolean)
    fun clearSection()
    fun isolate()
    fun hideSelection()
    fun zoomToSelection()
    fun showAll()
    fun clearSelection()
    fun dismissSheet()
}

/** The UI's state, written from any thread (snapshot state), read by the composition. */
class AppState {
    var name by mutableStateOf<String?>(null)
    /** Which drawing is open, for what is kept per drawing (its place, its recorded points). */
    var drawingKey by mutableStateOf<DrawingKey?>(null)
    var notice by mutableStateOf<Notice?>(null)
    var hasDrawing by mutableStateOf(false)

    /** A file is being opened: the drawing shown until now is hidden, not left under the progress. */
    var unloading by mutableStateOf(false)
    var layouts by mutableStateOf<List<String>>(emptyList())
    var layout by mutableStateOf(0u)
    var layers by mutableStateOf<List<Layer>>(emptyList())
    var gpu by mutableStateOf(true)
    var sheet by mutableStateOf<Sheet?>(null)
    var settings by mutableStateOf(AppSettings())
    /** Light or dark forced by the settings; null follows the system. */
    val darkOverride: Boolean? get() = settings.darkOverride
    var languages by mutableStateOf<List<LanguageOption>>(emptyList())
    /** The language the user picked (null: the system's). */
    var languageTag by mutableStateOf<String?>(null)
    var appVersion by mutableStateOf("")
    var is3d by mutableStateOf(false)
    var wireframe by mutableStateOf(false)
    var bbox by mutableStateOf<Bbox?>(null)
    var section by mutableStateOf<SectionState?>(null)
    var selection by mutableStateOf<SelectionUi?>(null)
    /** The drawing's own summary (format, objects, extents…) while the sheet loads it: null. */
    var info by mutableStateOf<List<EntityField>?>(null)
    var isolated by mutableStateOf(false)
    var viewer by mutableStateOf<Viewer?>(null)
    /** The measure tool is on; its points (in the view) and the angle they were set at. */
    var identifying by mutableStateOf(false)
    var measuring by mutableStateOf(false)
    var measure by mutableStateOf<List<MeasurePoint>>(emptyList())
    var measureMode by mutableStateOf(MeasureMode.Distance)
    var measureAngle: Angle? = null
    var canBack by mutableStateOf(false)
    var canForward by mutableStateOf(false)
    var versions by mutableStateOf<List<VersionName>>(emptyList())
    var papers by mutableStateOf<List<String>>(emptyList())
    /** What the drawing says about its place and units (null while opening). */
    var geoInfo by mutableStateOf<GeoInfo?>(null)
    /** What the user says about it (per drawing). */
    var drawingGeo by mutableStateOf(DrawingGeo())
    /** Drawings opened lately and starred ones (newest first), as the welcome screen lists them. */
    var recentFiles by mutableStateOf<List<RecentFile>>(emptyList())
    /** Coordinate systems applied lately (any drawing), newest first. */
    var recentCrs by mutableStateOf<List<String>>(emptyList())
    /** The drawing placed: null until built, or when it cannot be (see [georefError]). */
    var georef by mutableStateOf<Georef?>(null)
    var georefError by mutableStateOf<String?>(null)
    /** The device's position on the drawing, and what follows it. */
    var position by mutableStateOf(PositionState())
    /** Stakeout is on (its target once one is chosen); null: off. */
    var stakeout by mutableStateOf<StakeState?>(null)
    /** The points recorded for this drawing (its points file). */
    var recorded by mutableStateOf<List<RecordedPoint>>(emptyList())
    /** The survey points in the shown layout (0: the Points tool is left out). */
    var pointCount by mutableStateOf(0u)
    /** The map under the drawing is on. */
    var basemapOn by mutableStateOf(false)
    lateinit var actions: AppActions
    lateinit var host: View
}

/**
 * Turns wireframe off, as on leaving a layout: its toggle is offered only in
 * a 3D layout, so it must not carry into one (a sheet of viewports) that
 * cannot turn it off again. Returns whether it was on, i.e. whether the
 * drawing must be set shaded again.
 */
internal fun AppState.dropWireframe(): Boolean {
    val was = wireframe
    wireframe = false
    return was
}

/**
 * The drawing fills the screen (a platform view: an OpenGL surface or a
 * bitmap); the interface floats over it in Material 3.
 */
@Composable
fun ViewerApp(state: AppState, dark: Boolean) {
    val colors = MaterialTheme.colorScheme
    // Saved, so the page survives the restart a language change causes.
    var settingsOpen by rememberSaveable { mutableStateOf(false) }
    var aboutOpen by rememberSaveable { mutableStateOf(false) }
    Surface(Modifier.fillMaxSize(), color = colors.background) {
        Box(Modifier.fillMaxSize()) {
            AndroidView(factory = { state.host }, modifier = Modifier.fillMaxSize())

            if (state.unloading) {
                Box(Modifier.fillMaxSize().background(colors.background))
            }

            SelectionMarquee(state)

            // Back ends a measure or the ID Point before it leaves the app.
            androidx.activity.compose.BackHandler(enabled = state.measuring || state.identifying || state.stakeout != null) {
                when {
                    state.measuring ->
                        when (state.measureMode) {
                            MeasureMode.Area -> state.actions.toggleArea()
                            MeasureMode.Angle -> state.actions.toggleAngle()
                            MeasureMode.Distance -> state.actions.toggleMeasure()
                        }
                    state.identifying -> state.actions.toggleIdPoint()
                    else -> state.actions.toggleStakeout()
                }
            }

            PositionOverlay(state)

            MeasureOverlay(state)

            if (state.identifying && state.hasDrawing && !state.unloading) {
                // Settings and placement are read as the view draws; a change re-creates it.
                androidx.compose.runtime.key(state.viewer, state.layout, state.drawingKey, state.settings.coordinates, state.georef, state.drawingGeo) {
                    AndroidView(
                        factory = { IdPointView(it, { state.viewer }, { x, y, z -> state.readout(x, y, z) }) },
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }

            AnimatedVisibility(
                visible = !state.hasDrawing,
                modifier = Modifier.fillMaxSize(),
                exit = fadeOut(tween(200)),
            ) {
                Welcome(state)
            }

            TopBar(state, dark, { settingsOpen = true }, { aboutOpen = true }, Modifier.align(Alignment.TopStart))

            HistoryButtons(
                state,
                Modifier
                    .align(Alignment.TopStart)
                    .statusBarsPadding()
                    .padding(start = 12.dp, top = 68.dp),
            )

            MeasurePrompt(state, Modifier.align(Alignment.TopCenter).statusBarsPadding().padding(top = 68.dp))

            ShowAllButton(
                state,
                Modifier
                    .align(Alignment.TopEnd)
                    .statusBarsPadding()
                    .padding(end = 12.dp, top = 68.dp),
            )

            // Floating controls keep clear of the tool bar.
            val barClearance = if (state.hasDrawing) ToolBarHeight else 0.dp

            AnimatedVisibility(
                visible = state.hasDrawing,
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .navigationBarsPadding()
                    .padding(end = 16.dp, bottom = 16.dp + barClearance),
                enter = scaleIn(
                    spring(dampingRatio = Spring.DampingRatioMediumBouncy, stiffness = Spring.StiffnessLow),
                ) + fadeIn(),
                exit = scaleOut() + fadeOut(),
            ) {
                SmallFloatingActionButton(
                    onClick = { state.actions.fit() },
                    containerColor = colors.primaryContainer,
                    contentColor = colors.onPrimaryContainer,
                ) {
                    Icon(AppIcons.Fit, stringResource(R.string.fit_drawing))
                }
            }

            SurveyCards(
                state,
                Modifier
                    .align(Alignment.BottomStart)
                    .navigationBarsPadding()
                    .padding(start = 12.dp, end = 72.dp, bottom = 12.dp + barClearance),
            )

            AnimatedVisibility(
                visible = state.notice != null,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .navigationBarsPadding()
                    .padding(bottom = if (state.hasDrawing) 84.dp + barClearance else 24.dp),
                enter = slideInVertically(spring(stiffness = Spring.StiffnessMediumLow)) { it } + fadeIn(),
                exit = slideOutVertically { it } + fadeOut(),
            ) {
                val n = state.notice
                if (n != null) NoticePill(n) else Spacer(Modifier.height(40.dp))
            }

            AnimatedVisibility(
                visible = state.hasDrawing,
                modifier = Modifier.align(Alignment.BottomCenter),
                enter = slideInVertically { it } + fadeIn(),
                exit = slideOutVertically { it } + fadeOut(),
            ) {
                ToolBar(state)
            }

            // The map's credit, as its source asks, while it is shown: under the
            // title bar, where no button is, and dim.
            if (state.basemapOn && state.georef?.hasCrs() == true && state.layout == 0u) {
                Text(
                    basemapAttribution(state.settings.basemap),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.55f),
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .statusBarsPadding()
                        .padding(top = 64.dp)
                        .background(MaterialTheme.colorScheme.surface.copy(alpha = 0.4f), RoundedCornerShape(4.dp))
                        .padding(horizontal = 6.dp, vertical = 2.dp),
                )
            }

            when (state.sheet) {
                Sheet.Layouts -> LayoutsSheet(state)
                Sheet.Layers -> LayersSheet(state)
                Sheet.Section -> SectionSheet(state)
                Sheet.Details -> DetailsSheet(state)
                Sheet.Info -> InfoSheet(state)
                Sheet.Export -> ExportSheet(state)
                Sheet.Geo -> GeoSheet(state)
                Sheet.Snaps -> SnapsSheet(state)
                Sheet.RecordPoint -> RecordPointSheet(state)
                Sheet.Points -> PointsSheet(state)
                Sheet.Basemap -> BasemapSheet(state)
                null -> {}
            }

            SettingsPage(settingsOpen, onClose = { settingsOpen = false }) {
                SettingsScreen(state, onBack = { settingsOpen = false }, onAbout = { aboutOpen = true })
            }
            // After the settings page: the later back handler is the one that runs first.
            SettingsPage(aboutOpen, onClose = { aboutOpen = false }) {
                AboutScreen(state, onBack = { aboutOpen = false })
            }
        }
    }
}

/** A short welcome: the app, what to open, and how to move about once open. */
@Composable
private fun Welcome(state: AppState) {
    val onOpen = { state.actions.open() }
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        var shown by remember { mutableStateOf(false) }
        LaunchedEffect(Unit) { shown = true }
        AnimatedVisibility(
            visible = shown,
            enter = fadeIn(tween(500)) + slideInVertically(tween(500)) { it / 6 },
        ) {
            Column(
                Modifier.fillMaxSize().verticalScroll(rememberScrollState()).statusBarsPadding().navigationBarsPadding().padding(32.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                val colors = MaterialTheme.colorScheme
                Box(
                    Modifier
                        .size(112.dp)
                        .clip(CircleShape)
                        .background(colors.primaryContainer),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        AppIcons.Open,
                        contentDescription = null,
                        Modifier.size(48.dp),
                        tint = colors.onPrimaryContainer,
                    )
                }
                Spacer(Modifier.height(28.dp))
                Text(
                    stringResource(R.string.app_name),
                    style = MaterialTheme.typography.headlineMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                Spacer(Modifier.height(10.dp))
                Text(
                    stringResource(R.string.welcome_body),
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
                Spacer(Modifier.height(32.dp))
                Button(onClick = onOpen) {
                    Icon(AppIcons.Open, contentDescription = null, Modifier.size(18.dp))
                    Spacer(Modifier.size(8.dp))
                    Text(stringResource(R.string.choose_drawing))
                }
            }
        }
    }
}

/** A translucent bar over the drawing: its name, the layout, and the actions. */
@Composable
                RecentList(state)
            }
        }
    }
}

/** The starred drawings, then the recent ones: tap to open, the star to pin, the cross to forget. */
@Composable
private fun RecentList(state: AppState) {
    val files = remember(state.recentFiles) { listedRecent(state.recentFiles) }
    if (files.isEmpty()) return
    val colors = MaterialTheme.colorScheme
    Spacer(Modifier.height(32.dp))
    Text(
        stringResource(R.string.recent_files),
        style = MaterialTheme.typography.titleSmall,
        color = colors.onSurfaceVariant,
        modifier = Modifier.fillMaxWidth(),
    )
    Spacer(Modifier.height(4.dp))
    Column(Modifier.fillMaxWidth().widthIn(max = 480.dp)) {
        for (file in files) {
            androidx.compose.runtime.key(file.uri) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clip(MaterialTheme.shapes.medium)
                        .clickable { state.actions.openRecent(file) },
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(onClick = { state.actions.toggleFavorite(file) }) {
                        Icon(
                            if (file.favorite) AppIcons.Star else AppIcons.StarOutline,
                            contentDescription = stringResource(
                                if (file.favorite) R.string.recent_unstar else R.string.recent_star,
                            ),
                            tint = if (file.favorite) colors.primary else colors.onSurfaceVariant,
                        )
                    }
                    Text(
                        file.name,
                        Modifier.weight(1f),
                        style = MaterialTheme.typography.bodyLarge,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    IconButton(onClick = { state.actions.forgetRecent(file) }) {
                        Icon(
                            AppIcons.Close,
                            contentDescription = stringResource(R.string.recent_forget),
                            Modifier.size(18.dp),
                            tint = colors.onSurfaceVariant,
                        )
                    }
                }
private fun TopBar(state: AppState, dark: Boolean, onSettings: () -> Unit, onAbout: () -> Unit, modifier: Modifier = Modifier) {
    val colors = MaterialTheme.colorScheme
    var menu by remember { mutableStateOf(false) }
    Box(modifier.fillMaxWidth()) {
        // A scrim so the title stays readable over a busy drawing.
        Box(
            Modifier
                .matchParentSize()
                .background(
                    Brush.verticalGradient(
                        listOf(colors.surface.copy(alpha = 0.96f), Color.Transparent),
                    ),
                ),
        )
        TopAppBar(
            title = {
                Column {
                    Text(state.name ?: stringResource(R.string.app_name), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (state.hasDrawing && state.layout.toInt() < state.layouts.size) {
                        Text(
                            state.layouts[state.layout.toInt()],
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            },
            windowInsets = WindowInsets(0),
            modifier = Modifier.statusBarsPadding(),
            colors = TopAppBarDefaults.topAppBarColors(
                containerColor = Color.Transparent,
                navigationIconContentColor = colors.onSurface,
                titleContentColor = colors.onSurface,
                actionIconContentColor = colors.onSurfaceVariant,
            ),
            actions = {
                BarAction(stringResource(R.string.open), AppIcons.Open, { state.actions.open() })
                IconButton(onClick = { menu = true }) {
                    Icon(Icons.Filled.MoreVert, stringResource(R.string.more_options))
                }
                // App-wide items only: the drawing's tools are in the bottom bar.
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.dark_theme)) },
                        leadingIcon = { Icon(if (dark) AppIcons.Dark else AppIcons.Light, null) },
                        trailingIcon = { Checkbox(checked = dark, onCheckedChange = null) },
                        onClick = { state.actions.toggleDark() },
                    )
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.gpu_drawing)) },
                        leadingIcon = { Icon(AppIcons.Gpu, null) },
                        trailingIcon = { Checkbox(checked = state.gpu, onCheckedChange = null) },
                        onClick = { state.actions.toggleGpu() },
                    )
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.settings)) },
                        leadingIcon = { Icon(AppIcons.Settings, null) },
                        onClick = { menu = false; onSettings() },
                    )
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.about)) },
                        leadingIcon = { Icon(AppIcons.Info, null) },
                        onClick = { menu = false; onAbout() },
                    )
                }
            },
        )
    }
}

/** Back and Forward through the views visited: small, over the drawing's corner. */
@Composable
private fun HistoryButtons(state: AppState, modifier: Modifier = Modifier) {
    val colors = MaterialTheme.colorScheme
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        // Back stays in its place while Forward is shown (greyed out when there
        // is nothing to go back to), so a tap aimed at Back never lands on Forward.
        for ((label, icon, shown, enabled, act) in listOf(
            HistoryButton(stringResource(R.string.previous_view), AppIcons.Back, state.canBack || state.canForward, state.canBack) { state.actions.viewBack() },
            HistoryButton(stringResource(R.string.next_view), AppIcons.Forward, state.canForward, true) { state.actions.viewForward() },
        )) {
            AnimatedVisibility(
                visible = state.hasDrawing && shown,
                enter = scaleIn() + fadeIn(),
                exit = scaleOut() + fadeOut(),
            ) {
                FilledIconButton(
                    onClick = act,
                    enabled = enabled,
                    modifier = Modifier.size(32.dp),
                    colors = IconButtonDefaults.filledIconButtonColors(
                        containerColor = colors.surfaceContainerHigh.copy(alpha = 0.85f),
                        contentColor = colors.onSurface,
                    ),
                ) {
                    Icon(icon, label, Modifier.size(18.dp))
                }
            }
        }
    }
}

/** Brings everything back while an isolate or a hide is active. */
@Composable
private fun ShowAllButton(state: AppState, modifier: Modifier = Modifier) {
    val colors = MaterialTheme.colorScheme
    AnimatedVisibility(
        visible = state.hasDrawing && state.isolated,
        modifier = modifier,
        enter = scaleIn() + fadeIn(),
        exit = scaleOut() + fadeOut(),
    ) {
        FilledIconButton(
            onClick = { state.actions.showAll() },
            modifier = Modifier.size(32.dp),
            colors = IconButtonDefaults.filledIconButtonColors(
                containerColor = colors.surfaceContainerHigh.copy(alpha = 0.85f),
                contentColor = colors.onSurface,
            ),
        ) {
            Icon(AppIcons.ShowAll, stringResource(R.string.show_all), Modifier.size(18.dp))
        }
    }
}

private data class HistoryButton(
    val label: String,
    val icon: ImageVector,
    val shown: Boolean,
    val enabled: Boolean,
    val onClick: () -> Unit,
)

/** An icon button that says what it does on a long press. */
@Composable
private fun BarAction(label: String, icon: ImageVector, onClick: () -> Unit) {
    TooltipBox(
        positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
        tooltip = { PlainTooltip { Text(label) } },
        state = rememberTooltipState(),
    ) {
        IconButton(onClick = onClick) {
            Icon(icon, label)
        }
    }
}

@Composable
private fun NoticePill(n: Notice) {
    val colors = MaterialTheme.colorScheme
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = if (n.isError) colors.errorContainer else colors.inverseSurface,
        contentColor = if (n.isError) colors.onErrorContainer else colors.inverseOnSurface,
        tonalElevation = 2.dp,
        shadowElevation = 6.dp,
        modifier = Modifier.widthIn(max = 400.dp),
    ) {
        Row(
            Modifier.padding(start = 14.dp, end = 18.dp, top = 10.dp, bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (n.busy) {
                CircularProgressIndicator(
                    Modifier.size(16.dp),
                    color = LocalContentColor.current,
                    strokeWidth = 2.dp,
                )
                Spacer(Modifier.size(10.dp))
            } else if (n.isError) {
                Icon(Icons.Filled.Warning, null, Modifier.size(18.dp))
                Spacer(Modifier.size(10.dp))
            }
            Text(
                n.text,
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/**
 * The selection's box: a marching-ants rounded rectangle over the picked
 * entity, drawn each frame so it follows a pan or a zoom as the finger
 * moves it (the view is read in the draw, not held in the composition).
 */
@Composable
private fun SelectionMarquee(state: AppState) {
    val window = state.selection?.window ?: return
    val colors = MaterialTheme.colorScheme
    val march = rememberInfiniteTransition(label = "selection")
    val phase by march.animateFloat(
        0f,
        1f,
        infiniteRepeatable(tween(900, easing = LinearEasing)),
        label = "phase",
    )
    Canvas(Modifier.fillMaxSize()) {
        val screen = state.viewer?.screen() ?: return@Canvas
        fun at(x: Double, y: Double): Offset =
            screen.toPixel(x, y).let { (px, py) -> Offset(px.toFloat(), py.toFloat()) }
        val corners = listOf(
            at(window.minX, window.minY),
            at(window.maxX, window.minY),
            at(window.maxX, window.maxY),
            at(window.minX, window.maxY),
        )
        val left = corners.minOf { it.x }
        val top = corners.minOf { it.y }
        val right = corners.maxOf { it.x }
        val bottom = corners.maxOf { it.y }
        val outline = Path().apply {
            addRoundRect(
                RoundRect(
                    Rect(left, top, right, bottom),
                    CornerRadius(6.dp.toPx()),
                ),
            )
        }
        val dash = 7.dp.toPx()
        drawPath(
            outline,
            colors.primary,
            style = Stroke(
                1.5.dp.toPx(),
                pathEffect = PathEffect.dashPathEffect(floatArrayOf(dash, dash * 0.7f), -phase * dash * 1.7f),
            ),
        )
    }
}

/** Key/value rows, a key on the left and its value on the right. */
@Composable
private fun FieldRows(fields: List<EntityField>) {
    fields.forEachIndexed { i, f ->
        Row(Modifier.fillMaxWidth()) {
            Text(
                f.key,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.weight(0.42f).padding(vertical = 7.dp),
            )
            Text(
                f.value,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.weight(0.58f).padding(vertical = 7.dp),
            )
        }
        if (i < fields.lastIndex) {
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f))
        }
    }
}

/** The drawing itself: format, objects, layers, what is drawn, extents. */
@Composable
private fun InfoSheet(state: AppState) {
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        SheetTitle(stringResource(R.string.drawing_details))
        Column(Modifier.padding(horizontal = 16.dp)) {
            val info = state.info
            if (info == null) {
                Row(
                    Modifier.fillMaxWidth().padding(24.dp),
                    horizontalArrangement = Arrangement.Center,
                ) {
                    CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                }
            } else if (info.isEmpty()) {
                Text(
                    stringResource(R.string.details_unreadable),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 12.dp),
                )
            } else {
                FieldRows(info)
            }
        }
        Spacer(Modifier.height(24.dp))
    }
}

/** What was picked: its details, and what to do with it. */
@Composable
private fun DetailsSheet(state: AppState) {
    val sel = state.selection ?: return
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        SheetTitle(stringResource(R.string.details))
        Column(Modifier.padding(horizontal = 16.dp)) {
            val details = sel.details
            if (details == null) {
                Row(
                    Modifier.fillMaxWidth().padding(24.dp),
                    horizontalArrangement = Arrangement.Center,
                ) {
                    CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                }
            } else if (details.isEmpty()) {
                Text(
                    stringResource(R.string.nothing_known),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 12.dp),
                )
            } else {
                FieldRows(details + extentRows(state, sel.extent))
            }
            Row(
                Modifier.fillMaxWidth().padding(top = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                FilledTonalButton(
                    { state.actions.zoomToSelection() },
                    Modifier.weight(1f),
                    enabled = sel.window != null,
                ) {
                    Icon(AppIcons.Fit, null, Modifier.size(18.dp))
                    Spacer(Modifier.size(6.dp))
                    Text(stringResource(R.string.zoom_to))
                }
                FilledTonalButton({ state.actions.clearSelection(); state.actions.dismissSheet() }, Modifier.weight(1f)) {
                    Icon(AppIcons.Close, null, Modifier.size(18.dp))
                    Spacer(Modifier.size(6.dp))
                    Text(stringResource(R.string.deselect))
                }
            }
            Row(
                Modifier.fillMaxWidth().padding(top = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (!state.isolated) {
                    FilledTonalButton({ state.actions.isolate() }, Modifier.weight(1f)) {
                        Icon(AppIcons.Isolate, null, Modifier.size(18.dp))
                        Spacer(Modifier.size(6.dp))
                        Text(stringResource(R.string.isolate))
                    }
                    FilledTonalButton({ state.actions.hideSelection() }, Modifier.weight(1f)) {
                        Icon(AppIcons.Hide, null, Modifier.size(18.dp))
                        Spacer(Modifier.size(6.dp))
                        Text(stringResource(R.string.hide))
                    }
                } else {
                    FilledTonalButton({ state.actions.showAll() }, Modifier.fillMaxWidth()) {
                        Icon(AppIcons.ShowAll, null, Modifier.size(18.dp))
                        Spacer(Modifier.size(6.dp))
                        Text(stringResource(R.string.show_all))
                    }
                }
            }
        }
        Spacer(Modifier.height(24.dp))
    }
}

@Composable
private fun SheetTitle(text: String, modifier: Modifier = Modifier) {
    Text(
        text,
        style = MaterialTheme.typography.headlineSmall,
        modifier = modifier.padding(horizontal = 24.dp, vertical = 10.dp),
    )
}

/** The drawing's range along a section axis. */
private fun Bbox.lo(axis: Int) =
    when (axis) {
        0 -> minX
        1 -> minY
        else -> minZ
    }

private fun Bbox.hi(axis: Int) =
    when (axis) {
        0 -> maxX
        1 -> maxY
        else -> maxZ
    }

private fun Bbox.mid(axis: Int) = (lo(axis) + hi(axis)) / 2.0

/**
 * The section plane: an axis, a slider along it (the cut follows the finger:
 * the buffers stay, only the shaders clip), and which side is kept.
 */
@Composable
private fun SectionSheet(state: AppState) {
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        SheetTitle(stringResource(R.string.section))
        val bbox = state.bbox
        val section = state.section
        Column(Modifier.padding(horizontal = 16.dp)) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                for (a in 0..2) {
                    FilterChip(
                        selected = section?.axis == a,
                        onClick = {
                            state.actions.setSection(a, section?.at ?: bbox!!.mid(a), section?.flip ?: false)
                        },
                        label = { Text("XYZ"[a].toString()) },
                        enabled = bbox != null,
                    )
                }
                Spacer(Modifier.weight(1f))
                if (section != null) {
                    TextButton({ state.actions.clearSection() }) { Text(stringResource(R.string.off)) }
                }
            }
            if (section != null && bbox != null) {
                Slider(
                    value = section.at.coerceIn(bbox.lo(section.axis), bbox.hi(section.axis)).toFloat(),
                    onValueChange = {
                        state.actions.setSection(section.axis, it.toDouble(), section.flip)
                    },
                    valueRange = bbox.lo(section.axis).toFloat()..bbox.hi(section.axis).toFloat(),
                )
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        stringResource(R.string.keep_other_side),
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.weight(1f),
                    )
                    Switch(
                        checked = section.flip,
                        onCheckedChange = { state.actions.setSection(section.axis, section.at, it) },
                    )
                }
            } else {
                Text(
                    if (bbox == null) {
                        stringResource(R.string.no_3d_part)
                    } else {
                        stringResource(R.string.pick_axis)
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 12.dp),
                )
            }
            Text(
                stringResource(R.string.section_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 8.dp),
            )
        }
        Spacer(Modifier.height(24.dp))
    }
}

/** Which format to save the drawing as, and its options. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ExportSheet(state: AppState) {
    var format by remember { mutableStateOf(ExportFormat.Dwg) }
    var version by remember { mutableStateOf("R2018") }
    var paper by remember { mutableStateOf(state.papers.firstOrNull() ?: "Fit to drawing") }
    var width by remember { mutableStateOf(2048u) }
    var crs by remember { mutableStateOf(state.exportCrs() ?: "EPSG:3857") }
    val picked = state.selection?.handle
    var selectedOnly by remember { mutableStateOf(false) }
    // A picture is of the view, not of an entity.
    val canSelect = picked != null && format != ExportFormat.Png
    val selecting = canSelect && selectedOnly
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        SheetTitle(stringResource(R.string.save_as))
        Column(
            Modifier.padding(horizontal = 24.dp).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (f in ExportFormat.entries) {
                    FilterChip(selected = format == f, onClick = { format = f }, label = { Text(f.label) })
                }
            }
            if (format.versioned) {
                OptionRow(stringResource(R.string.version)) {
                    for (v in state.versions) {
                        FilterChip(
                            selected = version == v.key,
                            onClick = { version = v.key },
                            label = { Text(v.label) },
                        )
                    }
                }
            }
            if (format == ExportFormat.Pdf) {
                OptionRow(stringResource(R.string.paper)) {
                    for (p in state.papers) {
                        FilterChip(selected = paper == p, onClick = { paper = p }, label = { Text(p) })
                    }
                }
            }
            if (format == ExportFormat.Png) {
                OptionRow(stringResource(R.string.width)) {
                    for (w in listOf(1024u, 2048u, 4096u)) {
                        FilterChip(selected = width == w, onClick = { width = w }, label = { Text("$w px") })
                    }
                }
            }
            if (format.geo) {
                OutlinedTextField(
                    value = crs,
                    onValueChange = { crs = it.trim() },
                    label = { Text(stringResource(R.string.crs_label)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            if (canSelect) {
                Row(
                    Modifier.fillMaxWidth().toggleable(selectedOnly, onValueChange = { selectedOnly = it }),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Checkbox(checked = selectedOnly, onCheckedChange = null)
                    Spacer(Modifier.width(8.dp))
                    Text(stringResource(R.string.selected_only))
                }
            }
            Text(
                when {
                    format.versioned && selecting -> stringResource(R.string.export_hint_versioned_selected)
                    format.versioned -> stringResource(R.string.export_hint_versioned)
                    format.geo -> stringResource(R.string.export_hint_geo)
                    selecting -> stringResource(R.string.export_hint_view_selected)
                    else -> stringResource(R.string.export_hint_view)
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Button(
                onClick = { state.actions.export(ExportSpec(format, version, paper, width, crs, picked.takeIf { selecting })) },
                enabled = !format.geo || crs.isNotEmpty(),
                modifier = Modifier.align(Alignment.End),
            ) {
                Icon(AppIcons.Save, null, Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text(stringResource(R.string.save))
            }
        }
        Spacer(Modifier.height(24.dp))
    }
}

/** A labelled row of choices. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun OptionRow(label: String, content: @Composable () -> Unit) {
    Column {
        Text(label, style = MaterialTheme.typography.labelLarge)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) { content() }
    }
}

@Composable
private fun LayoutsSheet(state: AppState) {
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        SheetTitle(stringResource(R.string.layout))
        LazyColumn(Modifier.heightIn(max = 460.dp)) {
            itemsIndexed(state.layouts) { i, name ->
                val selected = i.toUInt() == state.layout
                ListItem(
                    headlineContent = {
                        Text(name, fontWeight = if (selected) FontWeight.SemiBold else null)
                    },
                    leadingContent = { RadioButton(selected = selected, onClick = null) },
                    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                    modifier = Modifier
                        .fillMaxWidth()
                        .selectable(selected = selected, role = Role.RadioButton) {
                            state.actions.chooseLayout(i.toUInt())
                        },
                )
            }
        }
        Spacer(Modifier.height(24.dp))
    }
}

/** A compact rounded search field: a magnifier, the text, and a clear button once there is some. */
@Composable
private fun SearchField(query: String, onChange: (String) -> Unit, modifier: Modifier = Modifier) {
    val colors = MaterialTheme.colorScheme
    Row(
        modifier
            .height(36.dp)
            .clip(CircleShape)
            .background(colors.surfaceContainerHighest)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(AppIcons.Search, null, Modifier.size(18.dp), tint = colors.onSurfaceVariant)
        Spacer(Modifier.width(8.dp))
        BasicTextField(
            value = query,
            onValueChange = onChange,
            singleLine = true,
            textStyle = MaterialTheme.typography.bodyMedium.copy(color = colors.onSurface),
            cursorBrush = SolidColor(colors.primary),
            modifier = Modifier.weight(1f),
            decorationBox = { inner ->
                Box(contentAlignment = Alignment.CenterStart) {
                    if (query.isEmpty()) {
                        Text(
                            stringResource(R.string.search_layers),
                            style = MaterialTheme.typography.bodyMedium,
                            color = colors.onSurfaceVariant,
                        )
                    }
                    inner()
                }
            },
        )
        if (query.isNotEmpty()) {
            Icon(
                AppIcons.Close,
                stringResource(R.string.clear_search),
                Modifier.size(18.dp).clip(CircleShape).clickable { onChange("") },
                tint = colors.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun LayersSheet(state: AppState) {
    var query by remember { mutableStateOf("") }
    // The layers whose name has the text (any case), with their index.
    val shown = remember(state.layers, query) {
        val q = query.trim()
        state.layers.withIndex().filter { q.isEmpty() || it.value.name.contains(q, ignoreCase = true) }
    }
    val filtered = query.isNotBlank()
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
                        stringResource(R.string.layers_shown, state.layers.count { it.visible }, state.layers.size)
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            // With a search, the buttons act on the layers found only.
            TextButton({ state.actions.setLayers(shown.map { it.index }, true) }) { Text(stringResource(R.string.all)) }
            TextButton({ state.actions.setLayers(shown.map { it.index }, false) }) { Text(stringResource(R.string.none)) }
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
}

/** A picked curve's length and area, in the chosen units. */
@Composable
private fun extentRows(state: AppState, extent: EntityExtent?): List<EntityField> {
    extent ?: return emptyList()
    val units = effectiveUnits(state.geoInfo, state.drawingGeo)
    val d = state.settings.coordinates
    return listOfNotNull(
        EntityField(stringResource(R.string.length), formatLength(extent.length, units, d)),
        extent.area?.let { EntityField(stringResource(R.string.area), formatArea(it, units, d)) },
    )
}
