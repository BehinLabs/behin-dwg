package dev.dwg.viewer

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import android.view.Menu
import android.view.MenuItem
import java.io.File
import kotlin.concurrent.thread
import uniffi.dwg_android.Drawing

class MainActivity : Activity() {
    private lateinit var view: DrawingView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        view = DrawingView(this)
        setContentView(view)
        // `--es path <file>` (for testing with adb: a name is looked for in the
        // app's own folder, which adb can push to), a VIEW intent, or ask.
        val files = getExternalFilesDir(null)
        val path = intent.getStringExtra("path")?.let { File(files, it) }
        when {
            path != null -> open(path, path.name)
            intent.data != null -> open(intent.data!!)
            savedInstanceState == null -> pick()
        }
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
        view.message = "Opening $name…"
        thread {
            val f = File(cacheDir, "open.bin")
            runCatching {
                contentResolver.openInputStream(uri)!!.use { i -> f.outputStream().use { i.copyTo(it) } }
            }.onFailure { runOnUiThread { failed(name, it) } }
                .onSuccess { open(f, name) }
        }
    }

    private fun open(file: File, name: String) {
        runOnUiThread { view.message = "Opening $name…" }
        thread {
            val d = runCatching { Drawing.open(file.absolutePath) }
            runOnUiThread {
                d.onSuccess {
                    title = name
                    view.show(it)
                }.onFailure { failed(name, it) }
            }
        }
    }

    private fun failed(name: String, e: Throwable) {
        Log.w(TAG, "$name: opening failed", e)
        view.message = "$name: ${e.message}"
    }

    override fun onCreateOptionsMenu(menu: Menu): Boolean {
        menu.add(0, OPEN, 0, "Open").setShowAsAction(MenuItem.SHOW_AS_ACTION_IF_ROOM)
        menu.add(0, LAYOUTS, 1, "Layouts")
        menu.add(0, LAYERS, 2, "Layers")
        menu.add(0, FIT, 3, "Fit")
        menu.add(0, DARK, 4, "Dark").setCheckable(true)
        return true
    }

    override fun onPrepareOptionsMenu(menu: Menu): Boolean {
        val open = view.drawing != null
        for (id in listOf(LAYOUTS, LAYERS, FIT)) menu.findItem(id).isEnabled = open
        menu.findItem(DARK).isChecked = view.dark
        return true
    }

    override fun onOptionsItemSelected(item: MenuItem): Boolean {
        val d = view.drawing
        when (item.itemId) {
            OPEN -> pick()
            FIT -> view.fit()
            DARK -> view.dark = !view.dark
            LAYOUTS -> if (d != null) {
                val names = d.layouts().toTypedArray()
                AlertDialog.Builder(this)
                    .setTitle("Layout")
                    .setSingleChoiceItems(names, view.layout.toInt()) { dlg, i ->
                        dlg.dismiss()
                        view.show(d, i.toUInt())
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
                    .setPositiveButton("OK") { _, _ -> view.requestRender() }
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
    }
}
