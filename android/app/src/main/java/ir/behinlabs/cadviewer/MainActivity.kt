package ir.behinlabs.cadviewer

import android.app.ActivityManager
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.opengl.GLSurfaceView
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import android.widget.Toast
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.FileProvider
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalConfiguration
import java.io.File
import java.util.concurrent.Executors
import kotlin.concurrent.thread
import kotlin.math.abs
import uniffi.dwg_android.Drawing
import uniffi.dwg_android.EntityField
import uniffi.dwg_android.PointInfo
import uniffi.dwg_android.PointScope
import uniffi.dwg_android.TextInfo
import uniffi.dwg_android.GeoInfo
import uniffi.dwg_android.Georef
import uniffi.dwg_android.Window

class MainActivity : ComponentActivity(), AppActions {
    private lateinit var root: FrameLayout
    private lateinit var viewer: Viewer
    private var drawing: Drawing? = null

    private val state = AppState()
    private lateinit var settingsStore: SettingsStore
    private lateinit var geoStore: DrawingGeoStore
    private lateinit var recentCrsStore: RecentCrsStore
    private lateinit var recentFilesStore: RecentFilesStore
    private lateinit var projectFoldersStore: ProjectFoldersStore
    private lateinit var layerStateStore: LayerStateStore
    private val position = PositionController(this, state) { viewer }
    private val measureStore by lazy { MeasureStore(File(filesDir, "measures")) }
    private val fileWorker = Executors.newSingleThreadExecutor()
    private val basemap by lazy { BasemapDriver(this, state) { viewer } }

    private val picker =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            uri?.let {
                keepAccess(it)
                open(it)
            }
        }

    private val folderPicker =
        registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
            uri?.let(::addProjectFolder)
        }

    /** What the save dialog is for: set when it opens, used when a file is chosen. */
    private var pendingExport: ExportSpec? = null

    private val saver =
        registerForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
            val spec = pendingExport
            pendingExport = null
            if (uri != null && spec != null) export(uri, spec)
        }

    /** The points export the save dialog is for. */
    private var pendingPoints: PointsExport? = null

    private val pointsSaver =
        registerForActivityResult(ActivityResultContracts.CreateDocument("text/csv")) { uri ->
            val spec = pendingPoints
            pendingPoints = null
            if (uri != null && spec != null) writePoints(uri, spec)
        }

    /** Asks for a points file (CSV, GPX or KML) to lay on the drawing. */
    private val importedPicker =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            uri?.let(::importPointsFile)
        }

    /** Asks for an MBTiles archive to use as the map's source. */
    private val mbtilesPicker =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            uri?.let(::importMbtilesFile)
        }

    /** The GPX text and point count waiting for the track's save dialog. */
    private var pendingTrackGpx: Pair<String, Int>? = null

    private val trackSaver =
        registerForActivityResult(ActivityResultContracts.CreateDocument("application/gpx+xml")) { uri ->
            val pending = pendingTrackGpx
            pendingTrackGpx = null
            if (uri != null && pending != null) writeTrack(uri, pending.first, pending.second)
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        installSplashScreen()
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        state.actions = this
        settingsStore = SettingsStore(this)
        geoStore = DrawingGeoStore(this)
        recentCrsStore = RecentCrsStore(this)
        state.recentCrs = distinctCrs(recentCrsStore.load(), ::resolveCrsOrNull)
        recentFilesStore = RecentFilesStore(this)
        state.recentFiles = recentFilesStore.load()
        projectFoldersStore = ProjectFoldersStore(this)
        state.projectFolders = projectFoldersStore.load()
        layerStateStore = LayerStateStore(this)
        BundledFonts.warmUp(this)
        state.settings = settingsStore.load()
        state.appVersion = appVersion()
        if (inAppLanguagePicker) {
            state.languages = shippedLanguages(this)
            state.languageTag = chosenLanguage(this)
        }
        root = FrameLayout(this)
        state.host = root
        val es3 = (getSystemService(ACTIVITY_SERVICE) as ActivityManager)
            .deviceConfigurationInfo.reqGlEsVersion >= 0x30000
        use(es3 && state.settings.gpu)
        setContent {
            // The drawing and the interface share one light or dark setting.
            val systemDark = (LocalConfiguration.current.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
                Configuration.UI_MODE_NIGHT_YES
            val dark = state.darkOverride ?: systemDark
            LaunchedEffect(dark) {
                enableEdgeToEdge(
                    statusBarStyle = SystemBarStyle.auto(Color.TRANSPARENT, Color.TRANSPARENT) { dark },
                    navigationBarStyle = SystemBarStyle.auto(Color.TRANSPARENT, Color.TRANSPARENT) { dark },
                )
                viewer.dark = dark
            }
            // Only on a cold start: not after a rotation or a recreate.
            var splash by rememberSaveable { mutableStateOf(savedInstanceState == null) }
            DwgTheme(darkTheme = dark, settings = state.settings) {
                ViewerApp(state, dark)
                if (splash) SplashOverlay(state.appVersion) { splash = false }
            }
        }
        // `--es path <file>` (for testing with adb: a name is looked for in the
        // app's own folder, which adb can push to), a VIEW intent, or the
        // welcome screen's button.
        val files = getExternalFilesDir(null)
        val path = intent.getStringExtra("path")?.let { File(files, it) }
        if (intent.hasExtra("cpu")) use(false)
        if (intent.hasExtra("rotate")) (viewer as? GlDrawingView)?.rotateAfterFit(intent.getFloatExtra("rotate", 0f).toDouble())
        if (intent.hasExtra("zoom")) viewer.zoomAfterFit(intent.getFloatExtra("zoom", 1f).toDouble())
        // `--es fix lat,lon[,height[,accuracy[,course]]]` (debug builds): a fixed position, shown at once.
        val fix = intent.getStringExtra("fix")
        if (fix != null && applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0) {
            val f = parseDebugFix(fix, System.currentTimeMillis())
            if (f == null) Log.w(TAG, "fix '$fix' not read: lat,lon[,height[,accuracy[,course]]]")
            position.fixedFix = f
            if (f != null) position.toggle()
        }
        when {
            path != null -> open(path, DrawingKey(path.name, path.absolutePath))
            intent.data != null -> open(intent.data!!)
        }
    }

    /** "v0.2": the installed version, or nothing if the package manager will not say. */
    private fun appVersion(): String = try {
        packageManager.getPackageInfo(packageName, 0).versionName?.let { "v$it" }.orEmpty()
    } catch (e: PackageManager.NameNotFoundException) {
        Log.w("DwgViewer", "version unavailable", e)
        ""
    }

    private fun systemDark() =
        resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES

    /** The system's light or dark setting changed: follow it (the menu can still override). */
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (state.darkOverride == null && ::viewer.isInitialized) viewer.dark = systemDark()
    }

    /** Draws on the GPU or the CPU from now on, keeping what is shown. */
    private fun use(gpu: Boolean) {
        val old = if (::viewer.isInitialized) viewer else null
        if (old != null && (old is GlDrawingView) == gpu) return
        val v: Viewer = if (gpu) GlDrawingView(this) { use(false) } else DrawingView(this)
        v.onMessage = ::onViewerMessage
        v.onPicked = ::onPicked
        v.onSelectionWindow = ::onSelectionWindow
        v.measuring = state.measuring
        v.onMeasurePoint = ::onMeasurePoint
        v.snapModes = state.settings.snapModes
        v.measureFrom = measureFrom()
        position.attach(v)
        v.onHistoryChanged = {
            state.canBack = v.history.canBack
            state.canForward = v.history.canForward
        }
        if (v is DrawingView) {
            v.onSceneInfo = { state.is3d = it }
            // The drawing was built for a new angle: where the selection sits now.
            v.onRebuilt = { state.selection?.let { s -> viewer.selectionWindow(s.handle) } }
        }
        if (v is GlDrawingView) {
            v.onSceneInfo = { d3, b ->
                state.is3d = d3
                state.bbox = b
                // The drawing was rebuilt: where the selection sits now.
                state.selection?.let { s -> viewer.selectionWindow(s.handle) }
            }
        }
        root.removeAllViews()
        root.addView(v.view, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        viewer = v
        state.gpu = v is GlDrawingView
        state.viewer = v
        if (old != null) {
            basemap.reattach()
            v.dark = old.dark
            old.drawing?.let {
                drawing = it
                v.show(it, old.layout)
            }
            // The cut survives a switch (the CPU path cannot draw it).
            state.selection?.let { s -> v.setSelected(s.handle) }
            state.section?.let { s -> (v as? GlDrawingView)?.setSection(s.axis, s.at, s.flip) }
            // The new view builds its own: the old one's scene and buffers go now.
            old.clear()
        } else {
            v.dark = systemDark()
        }
    }

    /** Messages from the viewers: progress or an error, or null to clear. */
    private fun onViewerMessage(notice: Notice?) {
        state.notice = notice
        // The new drawing is built (or failed): the old one is gone for good.
        if (notice?.busy != true) state.unloading = false
    }

    override fun onDestroy() {
        // A restart (a language change) opens it again; its native memory goes now.
        releaseDrawing()
        super.onDestroy()
    }

    override fun onStart() {
        super.onStart()
        position.resume()
    }

    override fun onStop() {
        super.onStop()
        position.pause()
    }

    override fun onPause() {
        super.onPause()
        (viewer.view as? GLSurfaceView)?.onPause()
    }

    override fun onResume() {
        super.onResume()
        (viewer.view as? GLSurfaceView)?.onResume()
    }

    override fun open() {
        if (busyOpening()) return
        picker.launch(arrayOf("*/*"))
    }

    /** Whether a drawing is still being opened, so another is refused (logged). */
    private fun busyOpening(): Boolean =
        state.opening.also { if (it) Log.i(TAG, "a drawing is still opening: another open ignored") }

    /**
     * Frees the open drawing at once: the viewer lets go of what it built of
     * it (scenes, GPU buffers), then the drawing itself is closed instead of
     * being left to the garbage collector, which does not see its native
     * memory (gigabytes for a big drawing) and would let the next drawing be
     * opened beside it. Work still running on it finishes first (UniFFI waits
     * for calls in flight); later calls on it fail and are caught.
     */
    private fun releaseDrawing() {
        val d = drawing ?: return
        drawing = null
        viewer.clear()
        runCatching { d.close() }
            .onSuccess { Log.i(TAG, "drawing released") }
            .onFailure { Log.w(TAG, "drawing not closed", it) }
    }

    override fun closeDrawing() {
        if (drawing == null && !state.hasDrawing) return
        // Modes that mean something only on a drawing.
        if (state.measuring) measure(state.measureMode)
        state.identifying = false
        if (state.stakeout != null) position.toggleStakeout()
        clearSelection()
        state.sheet = null
        state.notice = null
        state.isolated = false
        viewBeforeIsolate = null
        state.measure = emptyList()
        state.section = null
        state.bbox = null
        state.layouts = emptyList()
        state.layers = emptyList()
        state.layerStates = emptyList()
        state.recorded = emptyList()
        state.imported = emptyList()
        state.track = TrackState()
        state.savedMeasures = emptyList()
        state.name = null
        state.drawingKey = null
        releaseDrawing()
        state.hasDrawing = false
    }

    override fun openRecent(file: RecentFile) {
        if (busyOpening()) return
        open(Uri.parse(file.uri))
    }

    override fun addProjectFolder() {
        runCatching { folderPicker.launch(null) }
            .onFailure {
                Log.w(TAG, "no folder picker", it)
                state.notice = Notice(getString(R.string.folder_picker_missing), isError = true)
            }
    }

    /** Keeps read access to the picked tree and lists it (its name read off the main thread). */
    private fun addProjectFolder(tree: Uri) {
        runCatching { contentResolver.takePersistableUriPermission(tree, Intent.FLAG_GRANT_READ_URI_PERMISSION) }
            .onFailure { Log.w(TAG, "$tree: folder access not kept", it) }
        thread {
            val name = FolderReader.treeName(this, tree) ?: tree.lastPathSegment?.substringAfterLast(':') ?: "folder"
            runOnUiThread { updateFolders { withProjectFolder(it, ProjectFolder(name, tree.toString())) } }
        }
    }

    override fun removeProjectFolder(folder: ProjectFolder) {
        runCatching {
            contentResolver.releasePersistableUriPermission(Uri.parse(folder.uri), Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }.onFailure { Log.w(TAG, "${folder.uri}: no access to give back", it) }
        updateFolders { withoutProjectFolder(it, folder.uri) }
    }

    override fun openFolderDrawing(folder: ProjectFolder, entry: FolderEntry) {
        if (busyOpening()) return
        open(FolderReader.documentUri(Uri.parse(folder.uri), entry.documentId))
    }

    private fun updateFolders(change: (List<ProjectFolder>) -> List<ProjectFolder>) {
        val next = change(state.projectFolders)
        if (next == state.projectFolders) return
        state.projectFolders = next
        runCatching { projectFoldersStore.save(next) }.onFailure { Log.w(TAG, "project folders not saved", it) }
    }

    override fun toggleFavorite(file: RecentFile) = updateRecent { toggledFavorite(it, file.uri) }

    override fun forgetRecent(file: RecentFile) = updateRecent { withoutRecentFile(it, file.uri) }

    private fun updateRecent(change: (List<RecentFile>) -> List<RecentFile>) {
        val next = change(state.recentFiles)
        if (next == state.recentFiles) return
        // A drawing that left the list takes its preview along.
        val left = state.recentFiles.map { it.uri }.toSet() - next.map { it.uri }.toSet()
        if (left.isNotEmpty()) thread { deleteThumbnails(this, left) }
        state.recentFiles = next
        runCatching { recentFilesStore.save(next) }.onFailure { Log.w(TAG, "recent files not saved", it) }
    }

    /** Asks to read [uri] again after a restart; a provider that will not grant it just lists the file until it fails. */
    private fun keepAccess(uri: Uri) {
        runCatching { contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION) }
            .onFailure { Log.w(TAG, "$uri: read access not kept", it) }
    }

    /** The reader wants a file, so a document is copied into the cache first. */
    private fun open(uri: Uri) {
        val name = contentResolver.query(uri, null, null, null, null)?.use { c ->
            val i = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            if (i >= 0 && c.moveToFirst()) c.getString(i) else null
        } ?: "drawing"
        state.notice = Notice(getString(R.string.opening, name), busy = true)
        state.identifying = false
        state.unloading = true
        thread {
            val f = File(cacheDir, "open.bin")
            runCatching {
                contentResolver.openInputStream(uri)!!.use { i -> f.outputStream().use { i.copyTo(it) } }
            }.onFailure { runOnUiThread { failed(name, it) } }
                .onSuccess { runOnUiThread { open(f, DrawingKey(name, uri.toString())) } }
        }
    }

    /** Opens [file] (on the main thread; read on a worker), freeing the drawing open now first. */
    private fun open(file: File, key: DrawingKey) {
        val name = key.name
        state.notice = Notice(getString(R.string.opening, name), busy = true)
        state.identifying = false
        state.unloading = true
        // The old drawing goes before the new one is read, not after it is
        // shown: both at once ran a big pair out of memory. `unloading`
        // hides the empty view meanwhile.
        releaseDrawing()
        thread {
            // The shipped SHX and TrueType fonts (SHX after the drawing's own folder).
            val fonts = BundledFonts.dirs(this).map { it.absolutePath }
            val d = runCatching { Drawing.openWithFonts(file.absolutePath, fonts) }
            // Where it is: one walk of the objects, off the main thread.
            val placement = d.getOrNull()?.let { dr ->
                runCatching { place(dr, dr.geoInfo(), geoStore.load(key)) }
                    .onFailure { Log.w(TAG, "$name: geolocation not read", it) }
                    .getOrNull()
            }
            val recorded = if (d.isSuccess) position.loadRecorded(key) else emptyList()
            val imported = if (d.isSuccess) position.loadImported(key) else emptyList()
            val track = if (d.isSuccess) position.loadTrack(key) else emptyList()
            val measures = if (d.isSuccess) measureStore.load(key) else emptyList()
            val layerStates = if (d.isSuccess) layerStateStore.load(key) else emptyList()
            runOnUiThread {
            d.onSuccess {
                drawing = it
                show(placement)
                state.name = name
                state.drawingKey = key
                state.hasDrawing = true
                // Only a document can be opened again (a test file pushed by adb cannot).
                if (key.source.contains("://")) updateRecent { r -> withRecentFile(r, name, key.source, System.currentTimeMillis(), file.length()) }
                state.layouts = it.layouts()
                // The layout the file opens on, as the desktop does.
                val start = it.defaultLayout()
                state.layout = start
                countPoints()
                state.layers = it.layers()
                state.layerStates = layerStates
                state.sheet = null
                state.notice = null
                state.is3d = false
                state.wireframe = false
                state.bbox = null
                state.section = null
                state.selection = null
                viewer.setSelected(null)
                state.isolated = false
                viewBeforeIsolate = null
                state.measure = emptyList()
                state.recorded = recorded
                state.imported = imported
                state.track = TrackState(points = track)
                state.savedMeasures = measures
                // A target of the last drawing means nothing in this one.
                if (state.stakeout != null) state.stakeout = StakeState()
                state.versions = it.versions()
                state.papers = it.papers()
                (viewer as? GlDrawingView)?.clearSection()
                viewer.show(it, start)
                // The CPU view starts blank; the GPU view says when its scene is built.
                if (viewer !is GlDrawingView) state.unloading = false
            }.onFailure { failed(name, it) }
            }
            // The list's picture of it, once the drawing is on screen.
            val opened = d.getOrNull()
            if (opened != null && key.source.contains("://")) {
                runOnUiThread { savePreview(opened, key.source) }
            }
        }
    }

    /**
     * Keeps [d]'s list preview. On the GPU it is read back from the screen:
     * drawing it on the CPU would build a second copy of all the drawing's
     * shapes beside the GPU's, which ran a big drawing out of memory. The CPU
     * viewer draws it from the view it built for the screen.
     */
    private fun savePreview(d: Drawing, source: String) {
        val saved = { runOnUiThread { state.thumbnailRevision++ } }
        val gl = viewer as? GlDrawingView
        if (gl == null) {
            thread {
                // Closed meanwhile (another drawing opened): no preview.
                runCatching { d.defaultLayout() }
                    .onSuccess { saveThumbnail(this, d, it, source); saved() }
                    .onFailure { Log.w(TAG, "$source: preview not drawn", it) }
            }
            return
        }
        gl.capturePreview(THUMB_WIDTH) { bitmap ->
            if (bitmap == null) {
                Log.w(TAG, "$source: preview not read from the screen")
                return@capturePreview
            }
            thread {
                runCatching { writeThumbnail(this, bitmap, source) }
                    .onSuccess { saved() }
                    .onFailure { Log.w(TAG, "$source: preview not kept", it) }
                bitmap.recycle()
            }
        }
    }

    private fun failed(name: String, e: Throwable) {
        Log.w(TAG, "$name: opening failed", e)
        // The drawing that was open is already freed: back to the start screen.
        if (drawing == null && state.hasDrawing) closeDrawing()
        state.unloading = false
        state.notice = Notice("$name: ${e.message ?: getString(R.string.opening_failed)}", isError = true)
    }

    override fun fit() = viewer.fit()

    override fun viewBack() = viewer.history.goBack()

    override fun viewForward() = viewer.history.goForward()

    override fun toggleDark() {
        val dark = !(state.darkOverride ?: systemDark())
        updateSettings(state.settings.copy(themeMode = if (dark) ThemeMode.Dark else ThemeMode.Light))
    }

    override fun toggleWireframe() {
        val d = drawing ?: return
        if (!state.is3d || state.unloading) return
        state.wireframe = !state.wireframe
        d.setShaded(!state.wireframe)
        viewer.refresh()
    }

    override fun toggleGpu() = updateSettings(state.settings.copy(gpu = viewer !is GlDrawingView))

    /** Keeps [settings] and applies what is not drawn from them by the composition (the renderer). */
    override fun updateSettings(settings: AppSettings) {
        val old = state.settings
        state.settings = settings
        runCatching { settingsStore.save(settings) }
            .onFailure { Log.w(TAG, "settings not saved", it) }
        if (settings.gpu != state.gpu) use(settings.gpu)
        viewer.snapModes = settings.snapModes
        position.onGnssSettingsChanged(old, settings)
    }

    override fun chooseLanguage(tag: String?) {
        if (!inAppLanguagePicker) return
        state.languageTag = tag
        runCatching { ir.behinlabs.cadviewer.chooseLanguage(this, tag) }
            .onFailure { Log.w(TAG, "language not set", it) }
    }

    override fun showLayouts() {
        val d = drawing ?: return
        state.layouts = d.layouts()
        state.sheet = Sheet.Layouts
    }

    override fun showLayers() {
        val d = drawing ?: return
        state.layers = d.layers()
        state.sheet = Sheet.Layers
    }

    override fun showInfo() {
        val d = drawing ?: return
        val layout = state.layout
        state.info = null
        state.sheet = Sheet.Info
        thread {
            val rows = runCatching { d.summary(layout) }.getOrDefault(emptyList())
            runOnUiThread {
                if (state.sheet == Sheet.Info) state.info = rows
            }
        }
    }

    override fun showSelectionDetails() {
        if (state.selection == null) return
        state.sheet = Sheet.Details
    }

    override fun showSection() {
        if (viewer !is GlDrawingView) return
        state.sheet = Sheet.Section
    }

    override fun toggleIdPoint() {
        state.identifying = !state.identifying
        if (state.identifying) {
            if (state.stakeout != null) position.toggleStakeout()
            state.measuring = false
            viewer.measuring = false
            state.measure = emptyList()
            clearSelection()
            state.sheet = null
        }
    }

    override fun toggleMeasure() = measure(MeasureMode.Distance)

    override fun toggleArea() = measure(MeasureMode.Area)

    override fun toggleAngle() = measure(MeasureMode.Angle)

    /** Turns measuring in `mode` on, or off when it is on in that mode (the other mode switches over). */
    private fun measure(mode: MeasureMode) {
        val on = !(state.measuring && state.measureMode == mode)
        if (on) {
            state.identifying = false
            if (state.stakeout != null) position.toggleStakeout()
        }
        state.measuring = on
        state.measureMode = mode
        viewer.measuring = on
        state.measure = emptyList()
        viewer.measureFrom = null
        if (on) {
            // Taps give points now, not a selection.
            state.selection = null
            viewer.setSelected(null)
            state.sheet = null
        }
    }

    override fun clearMeasure() {
        state.measure = emptyList()
        viewer.measureFrom = null
    }

    override fun keepMeasure() {
        if (state.layout != 0u) return
        val angle = state.measureAngle ?: viewer.angle()
        if (abs(angle.elevation - 90.0) >= 1e-6) return
        val pts = state.measure
        val complete = when (state.measureMode) {
            MeasureMode.Distance -> pts.size == 2
            MeasureMode.Area -> pts.size >= 3
            MeasureMode.Angle -> pts.size == 3
        }
        if (!complete) return
        // Store drawing coordinates (not GPU-offset navigated coordinates) so kept measurements survive CPU/GPU switches and Isolate/Hide.
        val drawingPts = pts.map { p ->
            val (dx, dy) = viewer.drawingPointOf(p.x, p.y) ?: return
            p.copy(x = dx, y = dy)
        }
        state.savedMeasures = state.savedMeasures + SavedMeasure(state.measureMode, drawingPts)
        saveMeasures()
    }

    override fun clearSavedMeasures() {
        state.savedMeasures = emptyList()
        saveMeasures()
    }

    /** Writes the kept measurements (serialized off the main thread). */
    private fun saveMeasures() {
        val key = state.drawingKey ?: return
        val measures = state.savedMeasures
        fileWorker.execute { runCatching { measureStore.save(key, measures) } }
    }

    override fun undoMeasure() {
        state.measure = state.measure.dropLast(1)
        viewer.measureFrom = measureFrom()
    }

    override fun showSnaps() {
        state.sheet = Sheet.Snaps
    }

    override fun togglePosition() = position.toggle()

    override fun toggleFollow() = position.toggleFollow()

    override fun toggleHeadingUp() = position.toggleHeadingUp()

    override fun toggleStakeout() {
        if (state.stakeout == null) {
            // Taps choose the target now: not measure points, not the ID Point.
            if (state.measuring) measure(state.measureMode)
            state.identifying = false
            clearSelection()
            state.sheet = null
        }
        position.toggleStakeout()
    }

    override fun showBasemap() {
        if (drawing == null) return
        state.sheet = Sheet.Basemap
    }

    override fun setBasemapOn(on: Boolean) = basemap.setOn(on)

    override fun cacheBasemapArea() = basemap.cacheArea()

    override fun showPoints() {
        if (drawing == null) return
        state.sheet = Sheet.Points
    }

    override fun searchPoints(query: String, onResult: (List<PointInfo>) -> Unit) {
        val d = drawing ?: return onResult(emptyList())
        val layout = state.layout
        thread {
            val hits = runCatching { d.searchPoints(layout, query, POINT_HITS) }
                .onFailure { Log.w(TAG, "point search for \"$query\" failed", it) }
                .getOrDefault(emptyList())
            runOnUiThread { if (drawing === d && state.layout == layout) onResult(hits) }
        }
    }

    /** The point to zoom to once the viewer says where it is (the CPU and GPU paths place it differently). */
    private var zoomToPoint: ULong? = null

    override fun goToPoint(handle: ULong) {
        if (drawing == null) return
        zoomToPoint = handle
        onPicked(handle, null)
        viewer.selectionWindow(handle)
    }

    override fun showFind() {
        if (drawing == null) return
        state.sheet = Sheet.Find
    }

    override fun searchTexts(query: String, onResult: (List<TextInfo>) -> Unit) {
        val d = drawing ?: return onResult(emptyList())
        val layout = state.layout
        thread {
            val hits = runCatching { d.searchTexts(layout, query, TEXT_HITS) }
                .onFailure { Log.w(TAG, "text search failed", it) }.getOrDefault(emptyList())
            runOnUiThread { if (drawing === d && state.layout == layout) onResult(hits) }
        }
    }

    override fun exportPoints(spec: PointsExport) {
        pendingPoints = spec
        state.sheet = null
        pointsSaver.launch(pointsExportFileName(state.name ?: "drawing"))
    }

    /** Builds the CSV off the main thread and writes it to [uri]. */
    private fun writePoints(uri: Uri, spec: PointsExport) {
        val d = drawing ?: return
        val layout = state.layout
        // On the grid the ID Point shows, in its units.
        val georef = state.georef?.takeIf { !it.isIdentity() }
        val options = pointCsvOptions(spec, state.gridMap().units, state.settings.coordinates)
        val scope = when (spec.scope) {
            PointsScope.All -> PointScope.All
            PointsScope.VisibleLayers -> PointScope.VisibleLayers
            PointsScope.Selected -> PointScope.Selection(listOfNotNull(state.selection?.handle))
        }
        thread {
            val result = runCatching {
                val count = d.pointsInScope(layout, scope)
                val text = d.pointsCsv(layout, scope, options, georef)
                val out = contentResolver.openOutputStream(uri, "wt") ?: error(getString(R.string.cannot_write))
                out.use { it.write(text.toByteArray(Charsets.UTF_8)) }
                count
            }
            runOnUiThread {
                result.onSuccess {
                    Toast.makeText(this, getString(R.string.points_saved, it.toInt()), Toast.LENGTH_SHORT).show()
                }.onFailure {
                    Log.w(TAG, "points export failed", it)
                    state.notice = Notice(getString(R.string.points_not_saved, it.message ?: getString(R.string.unknown_error)), isError = true)
                }
            }
        }
    }

    /** Writes the recorded track as GPX (see [PositionController.trackGpx]). */
    private fun writeTrack(uri: Uri, gpx: String, count: Int) {
        thread {
            val result = runCatching {
                val out = contentResolver.openOutputStream(uri, "wt") ?: error(getString(R.string.cannot_write))
                out.use { it.write(gpx.toByteArray(Charsets.UTF_8)) }
                count
            }
            runOnUiThread {
                result.onSuccess { n ->
                    Toast.makeText(this, getString(R.string.points_saved, n), Toast.LENGTH_SHORT).show()
                }.onFailure {
                    Log.w(TAG, "track export failed", it)
                    state.notice = Notice(getString(R.string.points_not_saved, it.message ?: getString(R.string.unknown_error)), isError = true)
                }
            }
        }
    }

    /** Counts the layout's survey points (the Points tool is shown when there are some). */
    private fun countPoints() {
        val d = drawing ?: return
        val layout = state.layout
        state.pointCount = 0u
        thread {
            val n = runCatching { d.pointCount(layout) }
                .onFailure { Log.w(TAG, "points not counted", it) }.getOrDefault(0u)
            runOnUiThread { if (drawing === d && state.layout == layout) state.pointCount = n }
        }
    }

    override fun showRecordPoint() {
        if (state.position.here == null) return
        state.sheet = Sheet.RecordPoint
    }

    override fun recordPoint(number: String, code: String) = position.record(number, code)

    override fun importPoints() {
        importedPicker.launch(arrayOf("*/*"))
    }

    override fun clearImported() = position.clearImported()

    override fun toggleTrack() = position.toggleTrack()

    override fun clearTrack() = position.clearTrack()

    override fun importMbtiles() {
        mbtilesPicker.launch(arrayOf("*/*"))
    }

    /** Copies an MBTiles archive into the app's folder and makes it the map's source. */
    private fun importMbtilesFile(uri: Uri) {
        thread {
            val result = runCatching {
                val rawName = contentResolver.query(uri, null, null, null, null)?.use { c ->
                    val i = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (i >= 0 && c.moveToFirst()) c.getString(i) else null
                } ?: uri.lastPathSegment ?: "map.mbtiles"
                val name = File(rawName).name.takeIf { it.isNotBlank() } ?: "map.mbtiles"
                if (!name.endsWith(".mbtiles", ignoreCase = true)) error(getString(R.string.basemap_mbtiles_invalid))
                val dir = File(filesDir, "mbtiles").apply { mkdirs() }
                val tmp = File.createTempFile("import-", ".mbtiles.part", dir)
                try {
                    contentResolver.openInputStream(uri)?.use { i -> tmp.outputStream().use { i.copyTo(it) } }
                        ?: error(getString(R.string.cannot_write))
                    // Validate before replacing any existing archive of the same name.
                    MbtilesStore.open(tmp)?.close() ?: error(getString(R.string.basemap_mbtiles_invalid))
                    val f = File(dir, name)
                    if (!tmp.renameTo(f)) {
                        tmp.copyTo(f, overwrite = true)
                        tmp.delete()
                    }
                } catch (e: Throwable) {
                    tmp.delete()
                    throw e
                }
                name
            }
            runOnUiThread {
                result.onSuccess { name ->
                    basemap.mbtilesReplaced(name)
                    val p = state.settings.basemap
                    state.actions.updateSettings(state.settings.copy(basemap = p.copy(provider = BasemapProvider.Mbtiles, mbtilesName = name)))
                    Toast.makeText(this, getString(R.string.basemap_mbtiles_set, name), Toast.LENGTH_SHORT).show()
                }.onFailure {
                    Log.w(TAG, "MBTiles not read", it)
                    state.notice = Notice(getString(R.string.import_failed, it.message ?: getString(R.string.unknown_error)), isError = true)
                }
            }
        }
    }

    override fun exportTrack() {
        val gpx = position.trackGpx() ?: return
        pendingTrackGpx = gpx to state.track.points.size
        state.sheet = null
        trackSaver.launch(safeBaseName(state.name ?: "drawing") + "-track.gpx")
    }

    /** Reads an imported points file and lays it on the drawing (see [PositionController.importPoints]). */
    private fun importPointsFile(uri: Uri) {
        keepAccess(uri)
        thread {
            val result = runCatching {
                contentResolver.openInputStream(uri)?.use { it.readBytes().decodeToString() }
                    ?: error(getString(R.string.cannot_write))
            }.mapCatching { parseImportedPoints(it) ?: error(getString(R.string.points_none_imported)) }
            runOnUiThread {
                result.onSuccess { position.importPoints(it) }
                    .onFailure {
                        Log.w(TAG, "points file not read", it)
                        state.notice = Notice(getString(R.string.import_failed, it.message ?: getString(R.string.unknown_error)), isError = true)
                    }
            }
        }
    }

    /** The point a perpendicular is dropped from: the last one set. */
    private fun measureFrom(): Pair<Double, Double>? {
        // A finished distance or angle: the next tap starts again, from nothing.
        if (state.measure.size >= measureCapacity(state.measureMode)) return null
        return state.measure.lastOrNull()?.let { it.x to it.y }
    }

    /**
     * A point to measure from or to: a distance takes two (a third starts
     * again), an area any number. A snap replaces the tap it refines.
     */
    private fun onMeasurePoint(x: Double, y: Double, snap: SnapInfo?, tap: Long) {
        if (snap != null) {
            state.measure = withSnap(state.measure, tap, x, y, snap)
        } else {
            state.measure = withTap(state.measure, state.measureMode, MeasurePoint(x, y, tap = tap))
            state.measureAngle = viewer.angle()
        }
        viewer.measureFrom = measureFrom()
    }

    /** A drawing's place: what it says, what the user says, and the two combined. */
    private data class Placement(val info: GeoInfo?, val geo: DrawingGeo, val georef: Georef?, val error: String?)

    /** Combines the drawing's geolocation with the user's choices; slow-ish (proj setup): off the main thread. */
    private fun place(d: Drawing, info: GeoInfo?, geo: DrawingGeo): Placement {
        val r = runCatching { d.georef(geo.toSettings()) }
            .onFailure { Log.w(TAG, "georef not built: ${it.message}") }
        return Placement(info, geo, r.getOrNull(), r.exceptionOrNull()?.let { it.message ?: getString(R.string.unknown_error) })
    }

    private fun show(p: Placement?) {
        state.geoInfo = p?.info
        state.drawingGeo = p?.geo ?: DrawingGeo()
        state.georef = p?.georef
        state.georefError = p?.error
    }

    override fun showGeo() {
        if (drawing == null) return
        state.sheet = Sheet.Geo
    }

    override fun setDrawingGeo(geo: DrawingGeo) {
        val d = drawing ?: return
        val key = state.drawingKey ?: return
        val info = state.geoInfo
        runCatching { geoStore.save(key, geo) }.onFailure { Log.w(TAG, "${key.name}: geo settings not saved", it) }
        thread {
            val p = place(d, info, geo)
            runOnUiThread {
                // Another drawing opened meanwhile: this one's place is not wanted.
                if (drawing !== d) return@runOnUiThread
                show(p)
                if (p.error == null) rememberCrs(geo.crs)
                if (p.error == null && state.sheet == Sheet.Geo) state.sheet = null
            }
        }
    }

    /** Adds a coordinate system that placed the drawing to the recent ones the geo sheet lists. */
    private fun rememberCrs(crs: String?) {
        val next = withRecentCrs(state.recentCrs, crs.orEmpty(), ::resolveCrsOrNull)
        if (next == state.recentCrs) return
        state.recentCrs = next
        runCatching { recentCrsStore.save(next) }.onFailure { Log.w(TAG, "recent coordinate systems not saved", it) }
    }

    override fun showExport() {
        if (drawing == null) return
        state.sheet = Sheet.Export
    }

    /** Asks where to save, then writes (see [export]). */
    override fun export(spec: ExportSpec) {
        pendingExport = spec
        val base = (state.name ?: "drawing").substringBeforeLast('.')
        val suffix = if (spec.selection != null) "-selection" else ""
        state.sheet = null
        saver.launch("$base$suffix.${spec.format.extension}")
    }

    /** Builds the file off the main thread (slow for a large drawing) and writes it to [uri]. */
    private fun export(uri: Uri, spec: ExportSpec) {
        val d = drawing ?: return
        val (layout, angle, dark) = Triple(state.layout, viewer.angle(), viewer.dark)
        val name = (state.name ?: "drawing").substringBeforeLast('.')
        state.notice = Notice(getString(R.string.saving, spec.format.label), busy = true)
        thread {
            val result = runCatching {
                val bytes = d.export(
                    layout, spec.format.key, spec.version, dark, spec.paper,
                    spec.width, angle, spec.crs, name, spec.selection,
                )
                val out = contentResolver.openOutputStream(uri, "wt")
                    ?: error(getString(R.string.cannot_write))
                out.use { it.write(bytes) }
                bytes.size
            }
            runOnUiThread {
                result.onSuccess {
                    state.notice = null
                    Toast.makeText(this, getString(R.string.saved, spec.format.label, it / 1024), Toast.LENGTH_SHORT).show()
                }.onFailure {
                    Log.w(TAG, "export failed", it)
                    state.notice = Notice(getString(R.string.saving_failed, it.message ?: getString(R.string.unknown_error)), isError = true)
                }
            }
        }
    }

    /** Builds the picture in the cache and hands it to the system's share sheet. */
    override fun share(spec: ExportSpec) {
        val d = drawing ?: return
        val (layout, angle, dark) = Triple(state.layout, viewer.angle(), viewer.dark)
        val name = safeBaseName(state.name ?: "drawing")
        val suffix = if (spec.selection != null) "-selection" else ""
        state.sheet = null
        state.notice = Notice(getString(R.string.saving, spec.format.label), busy = true)
        thread {
            val result = runCatching {
                val bytes = d.export(
                    layout, spec.format.key, spec.version, dark, spec.paper,
                    spec.width, angle, spec.crs, name, spec.selection,
                )
                val dir = File(cacheDir, "shared").apply { mkdirs() }
                val f = File(dir, "$name$suffix.${spec.format.extension}")
                f.writeBytes(bytes)
                f
            }
            runOnUiThread {
                result.onSuccess { f ->
                    state.notice = null
                    val uri = FileProvider.getUriForFile(this, "$packageName.fileprovider", f)
                    val send = Intent(Intent.ACTION_SEND).apply {
                        type = spec.format.mime
                        putExtra(Intent.EXTRA_STREAM, uri)
                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    }
                    startActivity(Intent.createChooser(send, getString(R.string.share)))
                }.onFailure {
                    Log.w(TAG, "share export failed", it)
                    state.notice = Notice(getString(R.string.saving_failed, it.message ?: getString(R.string.unknown_error)), isError = true)
                }
            }
        }
    }

    override fun chooseLayout(i: UInt) {
        val d = drawing ?: return
        // Isolate, hide and the selection belong to the layout they were made in.
        d.showAll()
        state.isolated = false
        viewBeforeIsolate = null
        state.selection = null
        viewer.setSelected(null)
        state.layout = i
        if (i != 0u) position.leaveModel()
        countPoints()
        state.sheet = null
        state.measure = emptyList()
        viewer.measureFrom = null
        if (state.dropWireframe()) d.setShaded(true)
        viewer.show(d, i)
    }

    override fun setLayer(i: UInt, visible: Boolean) {
        val d = drawing ?: return
        d.setLayerVisible(i, visible)
        state.layers = d.layers()
        viewer.layersChanged()
    }

    override fun setAllLayers(visible: Boolean) {
        val d = drawing ?: return
        for (i in d.layers().indices) d.setLayerVisible(i.toUInt(), visible)
        state.layers = d.layers()
        viewer.layersChanged()
    }

    override fun setLayers(indices: List<Int>, visible: Boolean) {
        val d = drawing ?: return
        for (i in indices) d.setLayerVisible(i.toUInt(), visible)
        state.layers = d.layers()
        viewer.layersChanged()
    }

    override fun setLayerVisibility(on: List<Int>, off: List<Int>) {
        val d = drawing ?: return
        for (i in on) d.setLayerVisible(i.toUInt(), true)
        for (i in off) d.setLayerVisible(i.toUInt(), false)
        state.layers = d.layers()
        viewer.layersChanged()
    }

    override fun saveLayerState(name: String) {
        val key = state.drawingKey ?: return
        if (name.isBlank()) return
        val layers = state.layers
        val next = withLayerState(state.layerStates, captureLayerState(name, layers.map { it.name }, layers.map { it.visible }))
        state.layerStates = next
        runCatching { layerStateStore.save(key, next) }.onFailure { Log.w(TAG, "layer states not saved", it) }
    }

    override fun restoreLayerState(layerState: LayerState) {
        val (on, off) = applyLayerState(layerState, state.layers.map { it.name })
        setLayerVisibility(on, off)
    }

    override fun deleteLayerState(name: String) {
        val key = state.drawingKey ?: return
        val next = withoutLayerState(state.layerStates, name)
        state.layerStates = next
        runCatching { layerStateStore.save(key, next) }.onFailure { Log.w(TAG, "layer states not saved", it) }
    }

    override fun setSection(axis: Int, at: Double, flip: Boolean) {
        state.section = SectionState(axis, at, flip)
        (viewer as? GlDrawingView)?.setSection(axis, at, flip)
    }

    override fun clearSection() {
        state.section = null
        (viewer as? GlDrawingView)?.clearSection()
    }

    /** A tap picked an entity: show it, and fetch its details. */
    private fun onPicked(handle: ULong?, window: Window?) {
        val d = drawing
        viewer.setSelected(handle)
        if (handle == null) {
            state.selection = null
            return
        }
        state.selection = SelectionUi(handle, window, null)
        state.sheet = Sheet.Details
        val fetched = handle
        thread {
            val rows = runCatching { d?.let { it.details(fetched) + pointRows(it, fetched) } }
                .onFailure { Log.w(TAG, "details of $fetched not read", it) }.getOrNull()
            val extent = runCatching { d?.entityExtent(fetched) }
                .onFailure { Log.w(TAG, "extent of $fetched not measured", it) }.getOrNull()
            runOnUiThread {
                if (state.selection?.handle == fetched) {
                    state.selection = state.selection?.copy(details = rows, extent = extent)
                }
            }
        }
    }

    /** The box of the selection, for the drawing as it is now. */
    private fun onSelectionWindow(handle: ULong, window: Window?) {
        if (state.selection?.handle == handle) {
            state.selection = state.selection?.copy(window = window)
        }
        if (zoomToPoint == handle) {
            zoomToPoint = null
            window?.let { viewer.zoomTo(it) }
        }
    }

    /** The view an isolate was made from, to return to when everything is shown again. */
    private var viewBeforeIsolate: ViewPoint? = null

    override fun isolate() {
        val d = drawing ?: return
        val sel = state.selection ?: return
        state.notice = Notice(getString(R.string.isolating), busy = true)
        viewBeforeIsolate = viewer.screen()?.let { ViewPoint(it.view, viewer.angle().azimuth, viewer.angle().elevation) }
        thread {
            runCatching { d.isolate(sel.handle) }
                .onSuccess {
                    runOnUiThread {
                        state.isolated = true
                        state.sheet = null
                        state.notice = null
                        viewer.history.suspend()
                        viewer.refresh(fit = true)
                    }
                }
                .onFailure { failed(getString(R.string.isolate), it) }
        }
    }

    override fun hideSelection() {
        val d = drawing ?: return
        val sel = state.selection ?: return
        state.notice = Notice(getString(R.string.hiding), busy = true)
        thread {
            runCatching { d.hide(state.layout, sel.handle) }
                .onSuccess {
                    runOnUiThread {
                        state.isolated = true
                        state.sheet = null
                        state.notice = null
                        viewer.refresh()
                    }
                }
                .onFailure { failed(getString(R.string.hide), it) }
        }
    }

    override fun showAll() {
        val d = drawing ?: return
        state.notice = Notice(getString(R.string.showing_all), busy = true)
        thread {
            runCatching { d.showAll() }
                .onSuccess {
                    runOnUiThread {
                        state.isolated = false
                        state.notice = null
                        // After an isolate, back to where it was made; after a hide, as it is.
                        val back = viewBeforeIsolate
                        viewBeforeIsolate = null
                        viewer.refresh(restore = back)
                        // A hide never suspended it; an isolate resumes once the view is back.
                        if (back == null) viewer.history.resume()
                    }
                }
                .onFailure { failed(getString(R.string.show_all), it) }
        }
    }

    override fun zoomToSelection() {
        val w = state.selection?.window ?: return
        state.sheet = null
        viewer.zoomTo(w)
    }

    override fun clearSelection() {
        state.selection = null
        viewer.setSelected(null)
    }

    override fun dismissSheet() {
        state.sheet = null
    }

    /** A point's number, height, code, description and attributes, after the entity's own rows. */
    private fun pointRows(d: Drawing, handle: ULong): List<EntityField> {
        val info = d.pointInfo(handle) ?: return emptyList()
        val units = effectiveUnits(state.geoInfo, state.drawingGeo)
        val display = state.settings.coordinates
        val rows = buildList {
            if (info.number.isNotEmpty()) add(EntityField(getString(R.string.point_number), info.number))
            info.z?.let { add(EntityField(getString(R.string.point_elevation), formatLength(it, units, display))) }
            if (info.code.isNotEmpty()) add(EntityField(getString(R.string.point_code), info.code))
            if (info.description.isNotEmpty()) add(EntityField(getString(R.string.point_description), info.description))
        }
        return rows + d.pointAttributes(handle)
    }

    companion object {
        const val TAG = "DwgViewer"
        /** Most search results listed. */
        const val POINT_HITS = 200u
        const val TEXT_HITS = 200u
    }
}
