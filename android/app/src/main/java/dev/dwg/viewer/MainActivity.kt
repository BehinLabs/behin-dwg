package dev.dwg.viewer

import android.app.Activity
import android.app.ActivityManager
import android.app.AlertDialog
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.opengl.GLSurfaceView
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.Menu
import android.view.MenuItem
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.widget.FrameLayout
import android.widget.TextView
import java.io.File
import kotlin.concurrent.thread
import uniffi.dwg_android.Drawing

class MainActivity : Activity() {
    private lateinit var root: FrameLayout
    private lateinit var note: TextView
    private lateinit var viewer: Viewer

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        root = FrameLayout(this)
        note = TextView(this).apply {
            gravity = Gravity.CENTER
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            val pad = (24 * resources.displayMetrics.density).toInt()
            setPadding(pad, pad, pad, pad)
        }
        setContentView(root)
        val es3 = (getSystemService(ACTIVITY_SERVICE) as ActivityManager)
            .deviceConfigurationInfo.reqGlEsVersion >= 0x30000
        use(es3)
        message("Open a drawing")
        // `--es path <file>` (for testing with adb: a name is looked for in the
        // app's own folder, which adb can push to), a VIEW intent, or ask.
        val files = getExternalFilesDir(null)
        val path = intent.getStringExtra("path")?.let { File(files, it) }
        if (intent.hasExtra("cpu")) use(false)
        if (intent.hasExtra("rotate")) (viewer as? GlDrawingView)?.rotateAfterFit(intent.getFloatExtra("rotate", 0f).toDouble())
        if (intent.hasExtra("zoom")) viewer.zoomAfterFit(intent.getFloatExtra("zoom", 1f).toDouble())
        when {
            path != null -> open(path, path.name)
            intent.data != null -> open(intent.data!!)
            savedInstanceState == null -> pick()
        }
    }

    /** Draws on the GPU or the CPU from now on, keeping what is shown. */
    private fun use(gpu: Boolean) {
        val old = if (::viewer.isInitialized) viewer else null
        if (old != null && (old is GlDrawingView) == gpu) return
        val v: Viewer = if (gpu) GlDrawingView(this) { use(false) } else DrawingView(this)
        v.onMessage = ::message
        root.removeAllViews()
        root.addView(v.view, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        root.addView(note, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        viewer = v
        if (old != null) {
            v.dark = old.dark
            old.drawing?.let { v.show(it, old.layout) }
        } else {
            v.dark = systemDark()
        }
    }

    private fun systemDark() =
        resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES

    /** The system's light or dark setting changed: follow it (the menu can still override). */
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        val dark = systemDark()
        if (viewer.dark != dark) viewer.dark = dark
        note.setTextColor(if (dark) Color.LTGRAY else Color.DKGRAY)
    }

    private fun message(text: String?) {
        note.text = text
        note.visibility = if (text == null) View.GONE else View.VISIBLE
        note.setTextColor(if (viewer.dark) Color.LTGRAY else Color.DKGRAY)
    }

    override fun onPause() {
        super.onPause()
        (viewer.view as? GLSurfaceView)?.onPause()
    }

    override fun onResume() {
        super.onResume()
        (viewer.view as? GLSurfaceView)?.onResume()
    }

    private fun pick() {
        val i = Intent(Intent.ACTION_OPEN_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType("*/*")
        startActivityForResult(i, PICK)
    }

    @Deprecated("Activity result API needs androidx")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == PICK && resultCode == RESULT_OK) data?.data?.let(::open)
    }

    /** The reader wants a file, so a document is copied into the cache first. */
    private fun open(uri: Uri) {
        val name = contentResolver.query(uri, null, null, null, null)?.use { c ->
            val i = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            if (i >= 0 && c.moveToFirst()) c.getString(i) else null
        } ?: "drawing"
        message("Opening $name…")
        thread {
            val f = File(cacheDir, "open.bin")
            runCatching {
                contentResolver.openInputStream(uri)!!.use { i -> f.outputStream().use { i.copyTo(it) } }
            }.onFailure { runOnUiThread { failed(name, it) } }
                .onSuccess { open(f, name) }
        }
    }

    private fun open(file: File, name: String) {
        runOnUiThread { message("Opening $name…") }
        thread {
            val d = runCatching { Drawing.open(file.absolutePath) }
            runOnUiThread {
                d.onSuccess {
                    title = name
                    message(null)
                    viewer.show(it)
                }.onFailure { failed(name, it) }
            }
        }
    }

    private fun failed(name: String, e: Throwable) {
        Log.w(TAG, "$name: opening failed", e)
        message("$name: ${e.message}")
    }

    override fun onCreateOptionsMenu(menu: Menu): Boolean {
        menu.add(0, OPEN, 0, "Open").setShowAsAction(MenuItem.SHOW_AS_ACTION_IF_ROOM)
        menu.add(0, LAYOUTS, 1, "Layouts")
        menu.add(0, LAYERS, 2, "Layers")
        menu.add(0, FIT, 3, "Fit")
        menu.add(0, DARK, 4, "Dark").setCheckable(true)
        menu.add(0, GPU, 5, "GPU drawing").setCheckable(true)
        return true
    }

    override fun onPrepareOptionsMenu(menu: Menu): Boolean {
        val open = viewer.drawing != null
        for (id in listOf(LAYOUTS, LAYERS, FIT)) menu.findItem(id).isEnabled = open
        menu.findItem(DARK).isChecked = viewer.dark
        menu.findItem(GPU).isChecked = viewer is GlDrawingView
        return true
    }

    override fun onOptionsItemSelected(item: MenuItem): Boolean {
        val d = viewer.drawing
        when (item.itemId) {
            OPEN -> pick()
            FIT -> viewer.fit()
            DARK -> viewer.dark = !viewer.dark
            GPU -> use(viewer !is GlDrawingView)
            LAYOUTS -> if (d != null) {
                val names = d.layouts().toTypedArray()
                AlertDialog.Builder(this)
                    .setTitle("Layout")
                    .setSingleChoiceItems(names, viewer.layout.toInt()) { dlg, i ->
                        dlg.dismiss()
                        viewer.show(d, i.toUInt())
                    }
                    .show()
            }
            LAYERS -> if (d != null) {
                val layers = d.layers()
                AlertDialog.Builder(this)
                    .setTitle("Layers")
                    .setMultiChoiceItems(
                        layers.map { it.name }.toTypedArray(),
                        layers.map { it.visible }.toBooleanArray(),
                    ) { _, i, on -> d.setLayerVisible(i.toUInt(), on) }
                    .setPositiveButton("OK") { _, _ -> viewer.layersChanged() }
                    .show()
            }
            else -> return super.onOptionsItemSelected(item)
        }
        return true
    }

    companion object {
        const val TAG = "DwgViewer"
        private const val PICK = 1
        private const val OPEN = 1
        private const val LAYOUTS = 2
        private const val LAYERS = 3
        private const val FIT = 4
        private const val DARK = 5
        private const val GPU = 6
    }
}
