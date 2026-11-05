package ir.behinlabs.cadviewer

/** The measure's points after a tap: a distance takes two (a third starts again), an area any number. */
internal fun withTap(points: List<MeasurePoint>, mode: MeasureMode, p: MeasurePoint): List<MeasurePoint> {
    val restart = mode == MeasureMode.Distance && points.size >= 2
    return (if (restart) emptyList() else points) + p
}

/**
 * The measure's points once tap [tap] snapped to ([x], [y]): that tap's point
 * moves there. A tap no longer among the points (a later tap started again,
 * or it was undone or cleared) leaves them as they are.
 */
internal fun withSnap(points: List<MeasurePoint>, tap: Long, x: Double, y: Double, snap: SnapInfo): List<MeasurePoint> =
    points.map { if (it.tap == tap) MeasurePoint(x, y, snapped = true, kind = snap.kind, z = snap.z, tap = tap) else it }
