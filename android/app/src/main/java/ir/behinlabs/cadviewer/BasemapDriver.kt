package ir.behinlabs.cadviewer

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.widget.Toast
import java.io.File
import kotlin.concurrent.thread
import uniffi.dwg_android.Georef

/** What a map view is made for, to tell when the view has moved. */
internal data class MapKey(val georef: Georef, val minX: Double, val minY: Double, val maxX: Double, val maxY: Double, val upp: Double, val prefs: BasemapPrefs)

/**
 * The map under the drawing, for the activity: while it is on, watches the
 * view and, once it has come to rest, asks the [BasemapController] for the
 * tiles it shows. The map is for a plan of the model of a placed drawing.
 */
class BasemapDriver(
    private val context: Context,
    private val state: AppState,
    private val viewer: () -> Viewer,
) {
    private val handler = Handler(Looper.getMainLooper())
    private val store = TileStore(File(context.cacheDir, "tiles"), userAgent(context), File(context.filesDir, "mbtiles"))
    private val controller = BasemapController(store, { handler.post(it) }) { viewer().setBasemap(it) }
    private var seen: MapKey? = null
    private var applied: MapKey? = null
    private var shown = false

    private val tick = object : Runnable {
        override fun run() {
            check()
            if (state.basemapOn) handler.postDelayed(this, TICK_MS)
        }
    }

    /** Turns the map on or off. */
    fun setOn(on: Boolean) {
        if (state.basemapOn == on) return
        state.basemapOn = on
        if (on) {
            thread { runCatching { store.prune(MAX_CACHE_BYTES) }.onFailure { Log.w(TAG, "tile cache not pruned", it) } }
            applied = null
            seen = null
            handler.post(tick)
        } else {
            handler.removeCallbacks(tick)
            hide()
        }
    }

    /** The choices changed (source, opacity): the map is made again. */
    fun prefsChanged() {
        applied = null
        seen = null
    }

    /** Clears cached tiles for a replaced MBTiles archive and triggers a rebuild. */
    fun mbtilesReplaced(name: String) {
        thread { runCatching { store.invalidateMbtiles(name) } }
        prefsChanged()
    }

    /** The viewer was replaced (GPU or CPU): it shows the map again. */
    fun reattach() {
        if (state.basemapOn) {
            applied = null
            seen = null
            shown = false
        }
    }

    /** Fetches and keeps the tiles of the screen and a little deeper, for use without a network. */
    fun cacheArea() {
        val key = currentKey()
        if (key == null || key.prefs.template() == null) {
            Toast.makeText(context, R.string.basemap_unavailable, Toast.LENGTH_SHORT).show()
            return
        }
        Toast.makeText(context, R.string.basemap_caching, Toast.LENGTH_SHORT).show()
        controller.cacheArea(MapView(key.georef, windowOf(key), key.upp, key.prefs)) { kept, asked ->
            val message = if (kept == asked) context.getString(R.string.basemap_cached, kept)
            else context.getString(R.string.basemap_cache_partial, kept, asked)
            Toast.makeText(context, message, Toast.LENGTH_LONG).show()
        }
    }

    private fun windowOf(k: MapKey) = uniffi.dwg_android.Window(k.minX, k.minY, k.maxX, k.maxY)

    private fun hide() {
        controller.stop()
        viewer().setBasemap(null)
        shown = false
        applied = null
        seen = null
    }

    private fun check() {
        val key = currentKey()
        if (key == null) {
            if (shown) hide()
            return
        }
        // Applied once the view has been still for a tick, not while it moves.
        if (key == applied) return
        if (key != seen) {
            seen = key
            return
        }
        applied = key
        shown = true
        if (key.prefs.template() == null) {
            hide()
            return
        }
        controller.update(MapView(key.georef, windowOf(key), key.upp, key.prefs))
    }

    /** The map's view, or null when there is no map to show here: no drawing, not placed, not a plan of the model. */
    private fun currentKey(): MapKey? {
        val g = state.georef ?: return null
        if (!state.hasDrawing || state.layout != 0u || !g.hasCrs()) return null
        val v = viewer()
        val angle = v.angle()
        if (angle.azimuth != 0.0 || angle.elevation != 90.0) return null
        val s = v.screen() ?: return null
        if (s.width <= 0 || s.height <= 0) return null
        val (w, h) = s.width.toFloat() to s.height.toFloat()
        val window = windowOf(
            listOf(v.coordinateAt(0f, 0f), v.coordinateAt(w, 0f), v.coordinateAt(0f, h), v.coordinateAt(w, h)),
        ) ?: return null
        return MapKey(g, window.minX, window.minY, window.maxX, window.maxY, s.view.unitsPerPixel, state.settings.basemap)
    }

    private companion object {
        const val TAG = "DwgViewer"
        const val TICK_MS = 300L
        const val MAX_CACHE_BYTES = 256L * 1024 * 1024

        /** Identifies the app to tile servers (OpenStreetMap's policy asks for it). */
        fun userAgent(context: Context): String {
            val version = runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }
                .getOrNull().orEmpty().ifEmpty { "dev" }
            return "CADViewer/$version (Android; ${context.packageName})"
        }
    }
}
