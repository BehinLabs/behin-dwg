package ir.behinlabs.cadviewer

import android.database.sqlite.SQLiteDatabase
import android.util.Log

/**
 * A basemap from an MBTiles archive: a SQLite file whose `tiles` table holds
 * each tile's picture. MBTiles counts rows from the south (TMS); the app's
 * tiles count from the north (XYZ), so the row is flipped here.
 */
class MbtilesStore private constructor(private val db: SQLiteDatabase?) {
    /** Whether the file opened as a database with a tiles table. */
    val opened: Boolean = db != null

    /** The tile's bytes (PNG or JPEG), or null when the archive has none. Blocks: call it off the main thread. */
    fun tile(z: Int, x: Int, y: Int): ByteArray? {
        val d = db ?: return null
        if (z !in 0..30) return null
        val row = (1L shl z) - 1 - y
        return try {
            d.rawQuery(
                "SELECT tile_data FROM tiles WHERE zoom_level=? AND tile_column=? AND tile_row=?",
                arrayOf(z.toString(), x.toString(), row.toString()),
            ).use { c -> if (c.moveToFirst()) c.getBlob(0) else null }
        } catch (e: Exception) {
            Log.w(MainActivity.TAG, "mbtiles tile $z/$x/$y not read", e)
            null
        }
    }

    fun close() {
        runCatching { db?.close() }
    }

    companion object {
        /** Opens an archive read-only; null when the file is not an MBTiles database. */
        fun open(file: java.io.File): MbtilesStore? {
            val db = runCatching { SQLiteDatabase.openDatabase(file.path, null, SQLiteDatabase.OPEN_READONLY) }
                .onFailure { Log.w(MainActivity.TAG, "${file.name} is not an MBTiles file", it) }
                .getOrNull() ?: return null
            val hasTiles = runCatching {
                db.rawQuery("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='tiles'", null).use { c ->
                    c.moveToFirst() && c.getLong(0) > 0
                }
            }.getOrDefault(false)
            if (!hasTiles) {
                Log.w(MainActivity.TAG, "${file.name} has no tiles table")
                db.close()
                return null
            }
            return MbtilesStore(db)
        }
    }
}
