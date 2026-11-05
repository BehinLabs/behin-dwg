package ir.behinlabs.cadviewer

import android.content.Context
import android.graphics.Bitmap
import android.util.Log
import java.io.File
import java.nio.ByteBuffer
import uniffi.dwg_android.Angle
import uniffi.dwg_android.Drawing
import uniffi.dwg_android.Window

/** How wide a list preview is drawn, in pixels. */
internal const val THUMB_WIDTH = 256

/** Margin kept around the drawing in its preview, as a share of the longer side. */
private const val THUMB_MARGIN = 0.06

/**
 * [w] grown to a square about its centre (and a little more for a margin), so
 * the drawing is drawn whole into a picture of the list's square preview.
 */
internal fun squared(w: Window): Window {
    val side = maxOf(w.maxX - w.minX, w.maxY - w.minY).let { if (it > 0) it * (1 + 2 * THUMB_MARGIN) else 1.0 }
    val cx = (w.minX + w.maxX) / 2
    val cy = (w.minY + w.maxY) / 2
    return Window(cx - side / 2, cy - side / 2, cx + side / 2, cy + side / 2)
}

/** Where the preview of the drawing opened from [uri] is kept. */
internal fun thumbnailFile(context: Context, uri: String): File =
    File(File(context.filesDir, "recent_thumbs"), "${DrawingKey("", uri).tag}.png")

/**
 * Draws [d]'s [layout] (a 3D model at its saved angle) as a small picture of the drawing and keeps it for
 * the welcome screen's list. Slow for a big drawing: call off the main thread.
 * A drawing that cannot be drawn just has no preview (logged).
 */
internal fun saveThumbnail(context: Context, d: Drawing, layout: UInt, uri: String) {
    runCatching {
        // As the viewer opens it: a solid model from the angle saved in the drawing, a plan from above.
        val angle = d.initialAngle(layout)
        val window = if (angle == Angle(0.0, 90.0)) d.initialWindow(layout) else d.boundsAt(layout, angle)
        val frame = d.renderAt(layout, angle, squared(window), THUMB_WIDTH.toUInt(), true, null)
        val bitmap = Bitmap.createBitmap(frame.width.toInt(), frame.height.toInt(), Bitmap.Config.ARGB_8888)
        bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(frame.rgba))
        writeThumbnail(context, bitmap, uri)
        bitmap.recycle()
    }.onFailure { Log.w("DwgViewer", "$uri: preview not drawn", it) }
}

/** Keeps [bitmap] as the list preview of the drawing opened from [uri]. Throws on a write failure. */
internal fun writeThumbnail(context: Context, bitmap: Bitmap, uri: String) {
    val file = thumbnailFile(context, uri)
    file.parentFile?.mkdirs()
    file.outputStream().use {
        check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)) { "PNG not written" }
    }
}

/** Takes the previews of drawings that left the list away. */
internal fun deleteThumbnails(context: Context, uris: Collection<String>) {
    for (uri in uris) {
        runCatching { thumbnailFile(context, uri).delete() }
            .onFailure { Log.w("DwgViewer", "$uri: preview not removed", it) }
    }
}
