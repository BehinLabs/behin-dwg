package ir.behinlabs.cadviewer

import android.util.Log
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import uniffi.dwg_android.Basemap
import uniffi.dwg_android.Georef
import uniffi.dwg_android.Tile
import uniffi.dwg_android.TileFile
import uniffi.dwg_android.Window
import uniffi.dwg_android.basemapTiles

/** The tile above this one, [levels] zooms up (the coarser tile that covers it); null past the world. */
internal fun parentOf(t: Tile, levels: Int): Tile? =
    if (levels < 0 || t.z < levels.toUInt()) null else Tile(t.z - levels.toUInt(), t.x shr levels, t.y shr levels)

/**
 * What to draw for the tiles a view needs: each tile when it is cached, else
 * the nearest cached tile above it (a coarser, blurred stand-in, until the
 * sharp one arrives). A stand-in is drawn only where a tile is missing:
 * drawn under tiles that are there too, it would show through them as
 * opacity. Coarsest first, so finer tiles cover; no tile twice.
 */
internal fun coverage(tiles: List<Tile>, isCached: (Tile) -> Boolean, levels: Int = PARENT_LEVELS): List<Tile> =
    tiles.mapNotNull { t ->
        if (isCached(t)) t else (1..levels).firstNotNullOfOrNull { k -> parentOf(t, k)?.takeIf(isCached) }
    }.distinct().sortedBy { it.z }

private const val PARENT_LEVELS = 3

/** Stands for "no file" in a lookup (a `File` is needed for the map's type). */
private val NOT_CACHED = java.io.File("")

/**
 * Runs a job at most once for any number of requests made before it starts:
 * the tiles of a view arrive one by one, and one rebuild after a burst of
 * them does what a rebuild for each would.
 */
internal class Coalescer(private val schedule: (Runnable) -> Unit) {
    private val queued = AtomicBoolean()

    fun request(job: () -> Unit) {
        if (!queued.compareAndSet(false, true)) return
        schedule {
            // Cleared before the job: a request made while it runs queues another.
            queued.set(false)
            job()
        }
    }
}

/** The view a map is made for: the drawing window on screen, the screen's scale and the choices. */
data class MapView(val georef: Georef, val window: Window, val unitsPerPixel: Double, val prefs: BasemapPrefs)

/**
 * Keeps the map under the drawing: for a view, the tiles it needs are taken
 * from the cache (what is there is shown at once) and the rest fetched in the
 * background, the map rebuilt as they arrive. Not for the main thread's work:
 * [update] returns at once.
 */
class BasemapController(
    private val store: TileStore,
    /** Runs on the main thread. */
    private val onMain: (() -> Unit) -> Unit,
    /** The map changed: draw it. */
    private val show: (Basemap) -> Unit,
) {
    val map: Basemap = Basemap()
    private val downloads: ExecutorService = Executors.newFixedThreadPool(DOWNLOADS)
    private val builder: ScheduledExecutorService = Executors.newSingleThreadScheduledExecutor()
    private val generation = AtomicInteger()
    private val arrivals = Coalescer { builder.schedule(it, ARRIVAL_DELAY_MS, TimeUnit.MILLISECONDS) }

    @Volatile
    private var latest: MapView? = null

    /** Shows the map for [view] and fetches what is missing. */
    fun update(view: MapView) {
        latest = view
        val gen = generation.incrementAndGet()
        builder.execute { rebuild(gen, fetch = true) }
    }

    /** Takes the map away; what is being fetched stops (a tile in flight still finishes into the cache). */
    fun stop() {
        latest = null
        generation.incrementAndGet()
        builder.execute { map.clear() }
    }

    private fun tilesOf(v: MapView) = basemapTiles(v.georef, v.window, v.unitsPerPixel, MAX_TILES.toUInt())

    private fun rebuild(gen: Int, fetch: Boolean) {
        val v = latest ?: return
        if (gen != generation.get()) return
        val template = v.prefs.template() ?: return
        // Open/update any MBTiles archive synchronously on this worker before checking or fetching tiles.
        runCatching { store.setArchive(v.prefs) }
        val tiles = runCatching { tilesOf(v) }
            .onFailure { Log.w(TAG, "map tiles not chosen", it) }.getOrDefault(emptyList())
        val have = HashMap<Tile, java.io.File>()
        val isCached = { t: Tile -> have.getOrPut(t) { store.cached(template, t) ?: NOT_CACHED }.let { it !== NOT_CACHED } }
        val files = coverage(tiles, isCached).map { TileFile(it, have.getValue(it).path) }
        map.setTiles(v.georef, files, v.prefs.coercedOpacity().toDouble())
        onMain { if (gen == generation.get()) show(map) }
        if (!fetch) return
        for (t in tiles.filter { tile -> !isCached(tile) }) {
            downloads.execute {
                if (gen != generation.get()) return@execute
                if (store.fetch(template, t) != null) arrivals.request { rebuild(gen, fetch = false) }
            }
        }
    }

    /**
     * Fetches and keeps the tiles of [view] and of the next [EXTRA_ZOOMS]
     * finer zooms (a few dozen tiles: not a bulk download), then calls
     * [done] on the main thread with how many were kept and how many asked.
     */
    fun cacheArea(view: MapView, done: (kept: Int, asked: Int) -> Unit) {
        val template = view.prefs.template() ?: return onMain { done(0, 0) }
        downloads.execute {
            val tiles = (0..EXTRA_ZOOMS).flatMap { k ->
                runCatching { basemapTiles(view.georef, view.window, view.unitsPerPixel / (1 shl k), CACHE_TILES.toUInt()) }
                    .getOrDefault(emptyList())
            }.distinct().take(CACHE_TILES)
            val kept = tiles.count { store.fetch(template, it) != null }
            onMain { done(kept, tiles.size) }
        }
    }

    private companion object {
        const val TAG = "DwgViewer"
        const val DOWNLOADS = 3
        /** Tiles that arrive within this of each other are shown by one rebuild. */
        const val ARRIVAL_DELAY_MS = 150L
        /** Most tiles a view asks for. */
        const val MAX_TILES = 24
        /** [cacheArea] goes this many zooms finer than the screen. */
        const val EXTRA_ZOOMS = 2
        /** Most tiles [cacheArea] keeps. */
        const val CACHE_TILES = 80
    }
}
