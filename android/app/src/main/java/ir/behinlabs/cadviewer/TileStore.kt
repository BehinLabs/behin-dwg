package ir.behinlabs.cadviewer

import android.util.Log
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import uniffi.dwg_android.Tile
import uniffi.dwg_android.basemapTilePath
import uniffi.dwg_android.basemapTileUrl
import uniffi.dwg_android.basemapTileValid

/**
 * Map tiles kept on disk and fetched when missing. A tile is fetched once and
 * kept (what OpenStreetMap's tile policy asks of a client: a cache, an
 * identifying User-Agent, no bulk downloads), so a drawing seen once is seen
 * again offline.
 */
class TileStore(private val root: File, private val userAgent: String, private val mbtilesDir: File? = null) {
    /** The MBTiles archive the map reads from (an MBTiles source), opened when it changes. */
    private val archiveLock = Any()
    private var archive: MbtilesStore? = null
    private var archiveName: String? = null
    private var archiveStamp: Long = -1L

    /** Points the store at the choice's archive, or none (call on a worker: a file is opened). */
    fun setArchive(prefs: BasemapPrefs, dir: File? = mbtilesDir) {
        val name = if (prefs.provider == BasemapProvider.Mbtiles) prefs.mbtilesName else null
        val file = if (dir != null && !name.isNullOrBlank()) File(dir, name) else null
        val stamp = file?.takeIf { it.isFile }?.lastModified() ?: -1L
        synchronized(archiveLock) {
            if (name == archiveName && stamp == archiveStamp) return
            archive?.close()
            archiveName = name
            archiveStamp = stamp
            archive = file?.let { f ->
                MbtilesStore.open(f).also { if (it == null) Log.w(TAG, "${f.name} is not usable as a map") }
            }
        }
    }

    /** Drops any disk-cached tiles extracted from an MBTiles archive (e.g. after replacing it). */
    fun invalidateMbtiles(name: String) {
        synchronized(archiveLock) {
            if (archiveName == name) {
                archive?.close()
                archive = null
                archiveName = null
                archiveStamp = -1L
            }
        }
        val sample = path(MBTILES_PREFIX + name, Tile(0u, 0u, 0u)) ?: return
        // path is <root>/<provider_key>/0/0/0.tile
        File(sample).parentFile?.parentFile?.parentFile?.deleteRecursively()
    }

    /** The cached file of a tile, or null when it is not there. */
    fun cached(template: String, tile: Tile): File? =
        path(template, tile)?.let(::File)?.takeIf { it.isFile && it.length() > 0 }

    private fun path(template: String, tile: Tile): String? = basemapTilePath(root.path, template, tile)

    /**
     * The tile's file: from the MBTiles archive when the source is one, else
     * downloaded into the cache. Null when there is no tile (a provider's
     * error page, or the network failed). Blocks: call it off the main thread.
     */
    fun fetch(template: String, tile: Tile): File? {
        cached(template, tile)?.let { return it }
        val target = path(template, tile)?.let(::File) ?: return null
        val bytes = if (template.startsWith(MBTILES_PREFIX)) {
            synchronized(archiveLock) { archive?.tile(tile.z.toInt(), tile.x.toInt(), tile.y.toInt()) }
        } else {
            fetchHttp(template, tile)
        }
        if (bytes == null || !basemapTileValid(bytes)) {
            Log.w(TAG, "tile ${tile.z}/${tile.x}/${tile.y} has no picture")
            return null
        }
        target.parentFile?.mkdirs()
        keep(target, bytes)
        return target
    }

    /** One tile over the network ([TileStore.fetch]'s other half). */
    private fun fetchHttp(template: String, tile: Tile): ByteArray? {
        val url = basemapTileUrl(template, tile) ?: return null
        val c = (URL(url).openConnection() as HttpURLConnection)
        return try {
            c.connectTimeout = TIMEOUT_MS
            c.readTimeout = TIMEOUT_MS
            c.setRequestProperty("User-Agent", userAgent)
            if (c.responseCode != HttpURLConnection.HTTP_OK) {
                Log.w(TAG, "tile $url: HTTP ${c.responseCode}")
                return null
            }
            c.inputStream.use { it.readBytes() }
        } catch (e: IOException) {
            Log.w(TAG, "tile $url not fetched: $e", e)
            null
        } finally {
            c.disconnect()
        }
    }

    /** Keeps the cache within [maxBytes] by removing the tiles used longest ago. */
    fun prune(maxBytes: Long) {
        val files = root.walkTopDown().filter { it.isFile }.toList()
        var total = files.sumOf { it.length() }
        for (f in files.sortedBy { it.lastModified() }) {
            if (total <= maxBytes) break
            total -= f.length()
            if (!f.delete()) Log.w(TAG, "cannot delete ${f.path}")
        }
    }

    private companion object {
        const val TAG = "DwgViewer"
        const val TIMEOUT_MS = 10_000
    }
}

/**
 * Writes [bytes] to [target] whole or not at all: a half file would be taken
 * for a tile. Each write has its own temporary file, so two threads fetching
 * the same tile never write into one file; the last rename wins with a whole
 * tile either way.
 */
internal fun keep(target: File, bytes: ByteArray) {
    val part = File.createTempFile(target.name, ".part", target.parentFile)
    try {
        part.writeBytes(bytes)
        if (!part.renameTo(target)) throw IOException("cannot move ${part.path} to ${target.path}")
    } finally {
        if (part.exists() && !part.delete()) Log.w("DwgViewer", "cannot delete ${part.path}")
    }
}
