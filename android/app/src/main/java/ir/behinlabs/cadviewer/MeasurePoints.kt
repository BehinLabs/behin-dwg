package ir.behinlabs.cadviewer

/** Most points a measure of [mode] takes before a tap starts again: a distance 2, an angle 3, an area no limit. */
internal fun measureCapacity(mode: MeasureMode): Int = when (mode) {
    MeasureMode.Distance -> 2
    MeasureMode.Angle -> 3
    MeasureMode.Area -> Int.MAX_VALUE
}

/** The measure's points after a tap: a distance takes two and an angle three (one more starts again), an area any number. */
internal fun withTap(points: List<MeasurePoint>, mode: MeasureMode, p: MeasurePoint): List<MeasurePoint> {
    val restart = points.size >= measureCapacity(mode)
    return (if (restart) emptyList() else points) + p
}

/**
 * The measure's points once tap [tap] snapped to ([x], [y]): that tap's point
 * moves there. A tap no longer among the points (a later tap started again,
 * or it was undone or cleared) leaves them as they are.
 */
internal fun withSnap(points: List<MeasurePoint>, tap: Long, x: Double, y: Double, snap: SnapInfo): List<MeasurePoint> =
    points.map { if (it.tap == tap) MeasurePoint(x, y, snapped = true, kind = snap.kind, z = snap.z, tap = tap) else it }
