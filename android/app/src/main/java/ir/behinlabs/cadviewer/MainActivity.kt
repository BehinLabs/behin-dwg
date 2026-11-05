package ir.behinlabs.cadviewer

import android.app.ActivityManager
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
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalConfiguration
import java.io.File
import kotlin.concurrent.thread
import uniffi.dwg_android.Drawing
import uniffi.dwg_android.Window

class MainActivity : ComponentActivity(), AppActions {
    private lateinit var root: FrameLayout
    private lateinit var viewer: Viewer
    private var drawing: Drawing? = null

    private val state = AppState()
    private lateinit var settingsStore: SettingsStore

    private val picker =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri -> uri?.let(::open) }

    /** What the save dialog is for: set when it opens, used when a file is chosen. */
    private var pendingExport: ExportSpec? = null

    private val saver =
        registerForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
            val spec = pendingExport
            pendingExport = null
            if (uri != null && spec != null) export(uri, spec)
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        installSplashScreen()
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        state.actions = this
        settingsStore = SettingsStore(this)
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
        when {
            path != null -> open(path, path.name)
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
            v.dark = old.dark
            old.drawing?.let {
                drawing = it
                v.show(it, old.layout)
            }
            // The cut survives a switch (the CPU path cannot draw it).
            state.selection?.let { s -> v.setSelected(s.handle) }
            state.section?.let { s -> (v as? GlDrawingView)?.setSection(s.axis, s.at, s.flip) }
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

    override fun onPause() {
        super.onPause()
        (viewer.view as? GLSurfaceView)?.onPause()
    }

    override fun onResume() {
        super.onResume()
        (viewer.view as? GLSurfaceView)?.onResume()
    }

    override fun open() {
        picker.launch(arrayOf("*/*"))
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
                .onSuccess { open(f, name) }
        }
    }

    private fun open(file: File, name: String) {
        state.notice = Notice(getString(R.string.opening, name), busy = true)
        state.identifying = false
        state.unloading = true
        thread {
            // The shipped SHX and TrueType fonts (SHX after the drawing's own folder).
            val fonts = BundledFonts.dirs(this).map { it.absolutePath }
            val d = runCatching { Drawing.openWithFonts(file.absolutePath, fonts) }
            runOnUiThread {
            d.onSuccess {
                drawing = it
                state.name = name
                state.hasDrawing = true
                state.layouts = it.layouts()
                // The layout the file opens on, as the desktop does.
                val start = it.defaultLayout()
                state.layout = start
                state.layers = it.layers()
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
                state.versions = it.versions()
                state.papers = it.papers()
                (viewer as? GlDrawingView)?.clearSection()
                viewer.show(it, start)
                // The CPU view starts blank; the GPU view says when its scene is built.
                if (viewer !is GlDrawingView) state.unloading = false
            }.onFailure { failed(name, it) }
            }
        }
    }

    private fun failed(name: String, e: Throwable) {
        Log.w(TAG, "$name: opening failed", e)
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
        state.settings = settings
        runCatching { settingsStore.save(settings) }
            .onFailure { Log.w(TAG, "settings not saved", it) }
        if (settings.gpu != state.gpu) use(settings.gpu)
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

    override fun showSection() {
        if (viewer !is GlDrawingView) return
        state.sheet = Sheet.Section
    }

    override fun toggleIdPoint() {
        state.identifying = !state.identifying
        if (state.identifying) {
            state.measuring = false
            viewer.measuring = false
            state.measure = emptyList()
            clearSelection()
            state.sheet = null
        }
    }

    override fun toggleMeasure() {
        val on = !state.measuring
        if (on) state.identifying = false
        state.measuring = on
        viewer.measuring = on
        state.measure = emptyList()
        if (on) {
            // Taps give points now, not a selection.
            state.selection = null
            viewer.setSelected(null)
            state.sheet = null
        }
    }

    override fun clearMeasure() {
        state.measure = emptyList()
    }

    /** A point to measure from or to (two make a measurement; a third starts again). */
    private fun onMeasurePoint(x: Double, y: Double, refined: Boolean) {
        if (refined) {
            // The vertex the last tap snapped to takes its place.
            if (state.measure.isNotEmpty()) state.measure = state.measure.dropLast(1) + MeasurePoint(x, y, snapped = true)
            return
        }
        val kept = if (state.measure.size >= 2) emptyList() else state.measure
        state.measure = kept + MeasurePoint(x, y)
        state.measureAngle = viewer.angle()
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

    override fun chooseLayout(i: UInt) {
        val d = drawing ?: return
        // Isolate, hide and the selection belong to the layout they were made in.
        d.showAll()
        state.isolated = false
        viewBeforeIsolate = null
        state.selection = null
        viewer.setSelected(null)
        state.layout = i
        state.sheet = null
        state.measure = emptyList()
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
            val rows = runCatching { d?.details(fetched) }.getOrNull()
            runOnUiThread {
                if (state.selection?.handle == fetched) {
                    state.selection = state.selection?.copy(details = rows)
                }
            }
        }
    }

    /** The box of the selection, for the drawing as it is now. */
    private fun onSelectionWindow(handle: ULong, window: Window?) {
        if (state.selection?.handle == handle) {
            state.selection = state.selection?.copy(window = window)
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

    companion object {
        const val TAG = "DwgViewer"
    }
}
