package ir.behinlabs.cadviewer

/**
 * The square read back from a frame for a drawing's list preview: the largest
 * square about the centre of a [width] x [height] surface, as (x, y, side) in
 * GL's coordinates (origin at the bottom left). Null for an empty surface.
 */
internal fun previewSquare(width: Int, height: Int): IntArray? {
    if (width <= 0 || height <= 0) return null
    val side = minOf(width, height)
    return intArrayOf((width - side) / 2, (height - side) / 2, side)
}

/**
 * [pixels] (rows of [rowBytes] bytes, bottom row first, as `glReadPixels`
 * gives them) with the rows in the order a bitmap wants: top row first.
 */
internal fun flipRows(pixels: ByteArray, rowBytes: Int): ByteArray {
    require(rowBytes > 0 && pixels.size % rowBytes == 0) {
        "${pixels.size} bytes are not whole rows of $rowBytes"
    }
    val rows = pixels.size / rowBytes
    val out = ByteArray(pixels.size)
    for (r in 0 until rows) {
        System.arraycopy(pixels, r * rowBytes, out, (rows - 1 - r) * rowBytes, rowBytes)
    }
    return out
}
