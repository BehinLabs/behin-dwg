package ir.behinlabs.cadviewer

/**
 * The bottom tool bar's model: categories, the tools in each, and when a
 * tool is shown, enabled or on. Every feature with a button belongs here (see
 * [ToolBar]); a new one adds a [ToolId], its place in [toolStates] and its
 * action in [run].
 */
enum class ToolCategory { Measure, Survey, View, Select, File }

enum class ToolId(val category: ToolCategory) {
    Distance(ToolCategory.Measure),
    Area(ToolCategory.Measure),
    Angle(ToolCategory.Measure),
    IdPoint(ToolCategory.Measure),
    Snaps(ToolCategory.Measure),
    CoordinateSystem(ToolCategory.Survey),
    Position(ToolCategory.Survey),
    Follow(ToolCategory.Survey),
    HeadingUp(ToolCategory.Survey),
    Stakeout(ToolCategory.Survey),
    RecordPoint(ToolCategory.Survey),
    Points(ToolCategory.Survey),
    Basemap(ToolCategory.Survey),
    Layers(ToolCategory.View),
    Layouts(ToolCategory.View),
    Section(ToolCategory.View),
    Wireframe(ToolCategory.View),
    Deselect(ToolCategory.Select),
    SelectionInfo(ToolCategory.Select),
    Search(ToolCategory.Select),
    Isolate(ToolCategory.Select),
    Hide(ToolCategory.Select),
    ShowAll(ToolCategory.Select),
    OpenFile(ToolCategory.File),
    CloseFile(ToolCategory.File),
    DrawingInfo(ToolCategory.File),
    SaveAs(ToolCategory.File),
}

/** What decides the tools' states; a snapshot of [AppState]. */
data class ToolContext(
    val ready: Boolean,
    val is3d: Boolean,
    val gpu: Boolean,
    val measuring: Boolean,
    /** Measuring an area (with [measuring]); else a distance or, with [measuringAngle], an angle. */
    val measuringArea: Boolean,
    /** Measuring an angle (with [measuring]). */
    val measuringAngle: Boolean = false,
    val identifying: Boolean,
    val wireframe: Boolean,
    val isolated: Boolean,
    val hasSelection: Boolean,
    /** The device's position is shown (or being waited for). */
    val positionOn: Boolean = false,
    /** A position is known on the drawing (a fix, and the drawing is placed). */
    val located: Boolean = false,
    val following: Boolean = false,
    val headingUp: Boolean = false,
    val stakingOut: Boolean = false,
    /** The model is shown (positions mean nothing on a paper layout). */
    val model: Boolean = true,
    /** The layout holds survey points (POINTs, blocks with attributes). */
    val hasPoints: Boolean = false,
    /** The map under the drawing is on. */
    val basemapOn: Boolean = false,
)

/** A tool as shown: `active` is null for an action, else whether its mode is on. */
data class ToolState(val id: ToolId, val enabled: Boolean, val active: Boolean?)

/** The tools shown, in order. Tools that cannot apply (3D only) are left out. */
fun toolStates(c: ToolContext): List<ToolState> = buildList {
    val r = c.ready
    add(ToolState(ToolId.Distance, r, c.measuring && !c.measuringArea && !c.measuringAngle))
    add(ToolState(ToolId.Area, r, c.measuring && c.measuringArea))
    add(ToolState(ToolId.Angle, r, c.measuring && c.measuringAngle))
    add(ToolState(ToolId.IdPoint, r, c.identifying))
    add(ToolState(ToolId.Snaps, r, null))
    add(ToolState(ToolId.CoordinateSystem, r, null))
    // In the model only: a position means nothing on a paper sheet.
    val plan = r && c.model
    add(ToolState(ToolId.Position, plan, c.positionOn))
    add(ToolState(ToolId.Follow, plan && c.positionOn, c.following))
    add(ToolState(ToolId.HeadingUp, plan && c.positionOn, c.headingUp))
    add(ToolState(ToolId.Stakeout, plan, c.stakingOut))
    add(ToolState(ToolId.RecordPoint, plan && c.located, null))
    add(ToolState(ToolId.Points, r, null))
    // Offered even where the map cannot show (no coordinate system, a paper
    // layout): the sheet explains and points to the way to fix it.
    add(ToolState(ToolId.Basemap, r, c.basemapOn))
    add(ToolState(ToolId.Layers, r, null))
    add(ToolState(ToolId.Layouts, r, null))
    if (c.is3d) {
        add(ToolState(ToolId.Section, r && c.gpu, null))
        add(ToolState(ToolId.Wireframe, r, c.wireframe))
    }
    add(ToolState(ToolId.Deselect, r && c.hasSelection, null))
    add(ToolState(ToolId.SelectionInfo, r && c.hasSelection, null))
    add(ToolState(ToolId.Search, r, null))
    add(ToolState(ToolId.Isolate, r && c.hasSelection && !c.isolated, null))
    add(ToolState(ToolId.Hide, r && c.hasSelection && !c.isolated, null))
    add(ToolState(ToolId.ShowAll, r && c.isolated, null))
    add(ToolState(ToolId.OpenFile, r, null))
    add(ToolState(ToolId.CloseFile, r, null))
    add(ToolState(ToolId.DrawingInfo, r, null))
    add(ToolState(ToolId.SaveAs, r, null))
}

/** The categories that have a tool shown, in order. */
fun categories(tools: List<ToolState>): List<ToolCategory> =
    ToolCategory.entries.filter { cat -> tools.any { it.id.category == cat } }

/** Whether a category holds a mode that is on (a dot on its tab). */
fun ToolCategory.hasActive(tools: List<ToolState>): Boolean =
    tools.any { it.id.category == this && it.active == true }

/** Runs a tool. */
fun AppActions.run(id: ToolId) = when (id) {
    ToolId.Distance -> toggleMeasure()
    ToolId.Area -> toggleArea()
    ToolId.Angle -> toggleAngle()
    ToolId.IdPoint -> toggleIdPoint()
    ToolId.Snaps -> showSnaps()
    ToolId.CoordinateSystem -> showGeo()
    ToolId.Position -> togglePosition()
    ToolId.Follow -> toggleFollow()
    ToolId.HeadingUp -> toggleHeadingUp()
    ToolId.Stakeout -> toggleStakeout()
    ToolId.RecordPoint -> showRecordPoint()
    ToolId.Points -> showPoints()
    ToolId.Basemap -> showBasemap()
    ToolId.Layers -> showLayers()
    ToolId.Layouts -> showLayouts()
    ToolId.Section -> showSection()
    ToolId.Wireframe -> toggleWireframe()
    ToolId.Deselect -> clearSelection()
    ToolId.SelectionInfo -> showSelectionDetails()
    ToolId.Search -> showFind()
    ToolId.Isolate -> isolate()
    ToolId.Hide -> hideSelection()
    ToolId.ShowAll -> showAll()
    ToolId.OpenFile -> open()
    ToolId.CloseFile -> closeDrawing()
    ToolId.DrawingInfo -> showInfo()
    ToolId.SaveAs -> showExport()
}

/** The narrowest a tool's cell in the panel may be, in dp. */
const val ToolCellMinDp = 76f

/** The most columns the panel lays out, however wide the screen. */
const val ToolPanelMaxColumns = 6

/**
 * The panel's columns for [count] tools in [widthDp]: as many as fit at
 * [minCellDp] each (at most [maxColumns]), then evened out over the rows the
 * tools need, so 5 tools in room for 4 make 3 + 2 rather than 4 + 1.
 */
fun panelColumns(
    count: Int,
    widthDp: Float,
    minCellDp: Float = ToolCellMinDp,
    maxColumns: Int = ToolPanelMaxColumns,
): Int {
    if (count <= 0) return 1
    require(minCellDp > 0f && maxColumns > 0) { "minCellDp and maxColumns must be positive" }
    val fit = (widthDp / minCellDp).toInt().coerceIn(1, maxColumns)
    val rows = (count + fit - 1) / fit
    return (count + rows - 1) / rows
}

/** The narrowest a category tab may be before the bar scrolls instead, in dp. */
const val CategoryTabMinDp = 64f

/** The widest a category tab grows on a wide screen, in dp. */
const val CategoryTabMaxDp = 120f

/**
 * A category tab's width for [count] tabs in [widthDp]: the width shared out
 * evenly (at most [maxDp]), or null when they do not fit at [minDp] and the
 * bar scrolls.
 */
fun categoryTabWidth(
    count: Int,
    widthDp: Float,
    minDp: Float = CategoryTabMinDp,
    maxDp: Float = CategoryTabMaxDp,
): Float? {
    if (count <= 0) return null
    val share = widthDp / count
    return if (share < minDp) null else share.coerceAtMost(maxDp)
}
