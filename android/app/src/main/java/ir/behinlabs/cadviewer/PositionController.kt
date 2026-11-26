package ir.behinlabs.cadviewer

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.util.Log
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import java.io.File
import java.util.concurrent.Executors
import kotlin.concurrent.thread
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.sin
import uniffi.dwg_android.SnapKind

/** What the position tools show. */
data class PositionState(
    /** Position is on: fixes are asked for (and shown once they come). */
    val on: Boolean = false,
    val fix: Fix? = null,
    /** The fix on the drawing; null before a fix, or when the drawing is not placed. */
    val here: Here? = null,
    /** The way the device faces, degrees from true north (compass, else course). */
    val heading: Double? = null,
    val follow: Boolean = false,
    val headingUp: Boolean = false,
    /** Why there is no position (permission, location off); null when fine. */
    val error: String? = null,
)

/** Stakeout's target (null until a tap chooses one) and what it snapped to. */
data class StakeState(val target: DrawingPoint? = null, val kind: SnapKind? = null)

/** A recorded track: whether recording is on, and the fixes kept so far. */
data class TrackState(val on: Boolean = false, val points: List<TrackPoint> = emptyList())

/**
 * The position tools behind [AppActions]: asks for the permission, runs the
 * [FixSource] and the compass while the activity is started, places each fix
 * on the drawing, moves the view to follow it, chooses stakeout targets and
 * records points.
 */
class PositionController(
    private val activity: ComponentActivity,
    private val state: AppState,
    private val viewer: () -> Viewer,
) {
    private val compass by lazy {
        CompassSource(activity) {
            @Suppress("DEPRECATION")
            if (Build.VERSION.SDK_INT >= 30) activity.display?.rotation ?: 0
            else (activity.getSystemService(android.content.Context.WINDOW_SERVICE) as WindowManager).defaultDisplay.rotation
        }
    }
    private var source: FixSource? = null
    private var running = false
    private var magnetic: Double? = null

    /** A fixed position instead of the system's (debug builds, `--es fix`). */
    var fixedFix: Fix? = null

    private val log by lazy { PointLog(pointsDir()) }
    private val importedLog by lazy { ImportedPointsLog(pointsDir()) }
    private val trackLog by lazy { TrackLog(pointsDir()) }
    private val fileWorker = Executors.newSingleThreadExecutor()

    private fun pointsDir() = File(activity.getExternalFilesDir(null) ?: activity.filesDir, "points")

    private val permission = activity.registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { granted ->
        if (granted.values.any { it }) {
            start()
        } else {
            Log.i(MainActivity.TAG, "location permission refused")
            state.position = PositionState(error = activity.getString(R.string.position_permission_denied))
            if (state.track.on) state.track = state.track.copy(on = false)
        }
    }

    /** The Bluetooth permission an external receiver needs (Android 12+). */
    private val bluetoothPermission = activity.registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { granted ->
        if (granted.values.any { it }) {
            start()
        } else {
            Log.i(MainActivity.TAG, "bluetooth permission refused")
            state.position = PositionState(error = activity.getString(R.string.position_permission_denied))
            if (state.track.on) state.track = state.track.copy(on = false)
        }
    }

    private fun permitted() = fixedFix != null ||
        state.settings.gnss == GnssSource.Bluetooth ||
        listOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)
            .any { ContextCompat.checkSelfPermission(activity, it) == PackageManager.PERMISSION_GRANTED }

    /** Whether the Bluetooth receiver still needs its permission (Android 12+ asks). */
    private fun bluetoothPermitted(): Boolean =
        Build.VERSION.SDK_INT < 31 || ContextCompat.checkSelfPermission(activity, Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED

    /** The new viewer takes the hooks (a GPU / CPU switch). */
    fun attach(v: Viewer) {
        v.onUserPan = {
            if (state.position.follow) state.position = state.position.copy(follow = false)
        }
        v.onPointTap = if (state.stakeout != null) ::pickTarget else null
    }

    fun toggle() {
        if (state.position.on) {
            stop()
            state.position = PositionState()
            if (state.track.on) state.track = state.track.copy(on = false)
            return
        }
        if (permitted()) {
            start()
        } else {
            permission.launch(arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION))
        }
    }

    private fun start() {
        state.position = PositionState(on = true, follow = true)
        resume()
    }

    /** The activity is started again: fixes again if the position is on. */
    fun resume() {
        if (!state.position.on || running) return
        val s = fixedFix?.let(::FixedFixSource) ?: when {
            state.settings.gnss == GnssSource.Bluetooth -> {
                if (!bluetoothPermitted()) {
                    bluetoothPermission.launch(arrayOf(Manifest.permission.BLUETOOTH_CONNECT))
                    return
                }
                val device = bondedDevice(activity, state.settings.gnssAddress)
                if (device == null) {
                    state.position = state.position.copy(error = activity.getString(R.string.gnss_none))
                }
                NmeaFixSource(device ?: return).also { nmea ->
                    nmea.onReconnecting = { attempt ->
                        state.position = state.position.copy(
                            error = activity.getString(R.string.gnss_reconnecting, attempt),
                        )
                    }
                }
            }
            else -> SystemFixSource(activity)
        }
        source = s
        running = true
        s.start(::onFix) { e ->
            state.position = state.position.copy(error = activity.getString(R.string.position_unavailable, e.message ?: e.javaClass.simpleName))
        }
        val compassOn = compass.start { h ->
            magnetic = h
            heading()?.let { if (it != state.position.heading) state.position = state.position.copy(heading = it) }
            follow()
        }
        if (!compassOn) Log.i(MainActivity.TAG, "no compass: the heading comes from the course")
    }

    /** The activity stopped: no fixes in the background. */
    fun pause() {
        if (!running) return
        running = false
        source?.stop()
        source = null
        compass.stop()
        magnetic = null
    }

    private fun stop() {
        pause()
        if (state.position.headingUp) northUp()
    }

    /** Restarts the position source when the user switches Device <-> Bluetooth or picks a new receiver while running. */
    fun onGnssSettingsChanged(old: AppSettings, new: AppSettings) {
        if (!state.position.on) return
        if (old.gnss == new.gnss && (new.gnss != GnssSource.Bluetooth || old.gnssAddress == new.gnssAddress)) return
        pause()
        if (permitted()) {
            state.position = state.position.copy(fix = null, here = null, error = null)
            resume()
        } else {
            state.position = PositionState()
            permission.launch(arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION))
        }
    }

    private fun onFix(f: Fix) {
        val p = state.position
        if (!p.on || !preferFix(p.fix, f)) return
        val here = place(f)
        val next = p.copy(fix = f, here = here, error = null)
        state.position = next.copy(heading = heading(next) ?: p.heading)
        follow()
        recordTrack(f, here)
    }

    /** Adds the fix to the track when it has moved (or waited) enough. */
    private fun recordTrack(f: Fix, here: Here?) {
        val t = state.track
        if (!t.on) return
        val last = t.points.lastOrNull()
        if (!trackWantsPoint(last, f.lat, f.lon, f.timeMillis)) return
        val p = TrackPoint(f.timeMillis, f.lat, f.lon, here?.point?.z, here?.point?.x, here?.point?.y)
        state.track = t.copy(points = t.points + p)
        val key = state.drawingKey
        if (key != null) fileWorker.execute { runCatching { trackLog.append(key, p) } }
    }

    /** Track recording on or off (turning it on also starts position if it is off). */
    fun toggleTrack() {
        val next = !state.track.on
        state.track = state.track.copy(on = next)
        if (next && !state.position.on) toggle()
    }

    /** A track cleared, on or off. */
    fun clearTrack() {
        state.track = state.track.copy(on = false, points = emptyList())
        val key = state.drawingKey ?: return
        fileWorker.execute { runCatching { trackLog.save(key, emptyList()) } }
    }

    /** The track as GPX text (call off the main thread: it is long). */
    fun trackGpx(): String? {
        val points = state.track.points
        if (points.isEmpty()) return null
        return gpxText(state.name ?: "drawing", points)
    }

    /** The drawing's recorded track (call off the main thread: a file read). */
    fun loadTrack(drawing: DrawingKey): List<TrackPoint> = trackLog.load(drawing)

    /**
     * Lays an imported file's points on the drawing (long/lat through the
     * placement, grid through its inverse), replaces what was imported
     * before, and keeps them in the drawing's file.
     */
    fun importPoints(file: ImportedFile) {
        val key = state.drawingKey ?: return
        val g = state.georef
        fileWorker.execute {
            val placed = file.points.mapNotNull { r ->
                val xy = when {
                    r.lat != null && r.lon != null && g != null && g.hasCrs() ->
                        runCatching { g.drawingAt(r.lon, r.lat) }.getOrNull()
                    r.north != null && r.east != null && g != null ->
                        runCatching { g.drawingGrid(r.east, r.north) }.getOrNull()
                    else -> null
                }
                xy?.let { ImportedPoint(r.number, r.code, r.z, it.x, it.y, r.lat, r.lon) }
            }
            val saved = runCatching { importedLog.save(key, placed) }
            activity.runOnUiThread {
                if (state.drawingKey == key) state.imported = placed
                saved.onSuccess {
                    val dropped = file.points.size - placed.size
                    val msg = activity.getString(R.string.points_imported, placed.size) +
                        (if (dropped > 0) " · " + activity.getString(R.string.points_skipped, dropped) else "")
                    Toast.makeText(activity, msg, Toast.LENGTH_SHORT).show()
                }.onFailure {
                    Log.w(MainActivity.TAG, "imported points not kept", it)
                    state.notice = Notice(activity.getString(R.string.import_failed, it.message ?: activity.getString(R.string.unknown_error)), isError = true)
                }
            }
        }
    }

    /** Takes the imported points off the drawing and out of its file. */
    fun clearImported() {
        val key = state.drawingKey ?: return
        state.imported = emptyList()
        fileWorker.execute { runCatching { importedLog.save(key, emptyList()) } }
    }

    /** The drawing's imported points (call off the main thread: a file read). */
    fun loadImported(drawing: DrawingKey): List<ImportedPoint> = importedLog.load(drawing)

    /** A fix on the drawing, through the drawing's placement and units. */
    private fun place(f: Fix): Here? {
        val g = state.georef?.takeIf { it.hasCrs() } ?: return null
        val l = runCatching { g.locate(f.lon, f.lat) }
            .onFailure { Log.w(MainActivity.TAG, "fix not placed", it) }.getOrNull() ?: return null
        val units = effectiveUnits(state.geoInfo, state.drawingGeo)
        return Here(DrawingPoint(l.x, l.y, heightInDrawing(f, units.metres, l.unitsPerMetre)), l.north, l.unitsPerMetre)
    }

    /** True heading: the compass (with the declination at the fix), else a moving fix's course. */
    private fun heading(p: PositionState = state.position): Double? {
        val f = p.fix
        val m = magnetic
        return when {
            m != null && f != null -> normDegrees(m + runCatching { declination(f) }.getOrDefault(0.0))
            m != null -> m
            f != null -> courseOf(f)
            else -> null
        }
    }

    fun toggleFollow() {
        val p = state.position
        if (!p.on) return
        state.position = p.copy(follow = !p.follow)
        follow()
    }

    fun toggleHeadingUp() {
        val p = state.position
        if (!p.on) return
        state.position = p.copy(headingUp = !p.headingUp)
        if (p.headingUp) northUp() else follow()
    }

    /** Back to the drawing's +Y up, about the same centre. */
    private fun northUp() {
        val v = viewer()
        val c = v.screen()?.view ?: return
        v.lookAt(c.centerX, c.centerY, 0.0)
    }

    /** Moves (follow) and turns (heading up) the view to the position, when it changed enough to show. */
    private fun follow() {
        val p = state.position
        val here = p.here ?: return
        if (!p.follow && !p.headingUp) return
        if (state.layout != 0u) return
        val v = viewer()
        val screen = v.screen() ?: return
        val now = screen.view
        val at = if (p.follow) v.viewPointOf(here.point.x, here.point.y) ?: return else now.centerX to now.centerY
        val rotation = if (p.headingUp) p.heading?.let { headingUpRotation(v, here, it) } else null
        val moved = hypot(at.first - now.centerX, at.second - now.centerY) / now.unitsPerPixel
        val turned = rotation?.let { abs(angleBetween(it, now.rotation)) } ?: 0.0
        if (moved < 0.5 && turned < Math.toRadians(0.5)) return
        v.lookAt(at.first, at.second, rotation)
    }

    /** The view's turn that puts a true heading up the screen at `here`. */
    private fun headingUpRotation(v: Viewer, here: Here, trueHeading: Double): Double? {
        val az = Math.toRadians(here.drawingAzimuth(trueHeading))
        val step = 1.0 / here.unitsPerMetre.coerceAtLeast(1e-12)
        val a = v.viewPointOf(here.point.x, here.point.y) ?: return null
        val b = v.viewPointOf(here.point.x + sin(az) * step, here.point.y + cos(az) * step) ?: return null
        return Math.PI / 2 - atan2(b.second - a.second, b.first - a.first)
    }

    /**
     * A paper layout is shown: the position and the stakeout mean nothing on
     * a sheet (their tools are off there), so both stop, rather than keep
     * the GPS running and the taps captured with no way to turn them off.
     */
    fun leaveModel() {
        if (state.stakeout != null) toggleStakeout()
        if (state.position.on) toggle()
    }

    fun toggleStakeout() {
        val on = state.stakeout == null
        state.stakeout = if (on) StakeState() else null
        viewer().onPointTap = if (on) ::pickTarget else null
    }

    /** A tap chooses the target: an imported point under the finger, else the snap there, else the point. */
    private fun pickTarget(x: Float, y: Float) {
        val v = viewer()
        v.snapPoint(x, y) { s ->
            if (state.stakeout == null) return@snapPoint
            val near = importedAt(v, x, y)
            if (near != null) {
                Log.i(MainActivity.TAG, "stakeout target imported ${near.number} at ${near.x}, ${near.y}")
                // Geodetic imports (GPX/KML/lat-lon) carry elevation in metres; convert to drawing units.
                val unitMetres = effectiveUnits(state.geoInfo, state.drawingGeo).metres
                val rawZ = if (near.lat != null && near.lon != null && near.z != null && unitMetres != null) {
                    near.z / unitMetres
                } else {
                    near.z
                }
                state.stakeout = StakeState(DrawingPoint(near.x, near.y, targetHeight(rawZ, state.is3d)))
                return@snapPoint
            }
            val c = s?.coordinate ?: v.coordinateAt(x, y) ?: return@snapPoint
            val z = targetHeight(s?.z, state.is3d)
            Log.i(MainActivity.TAG, "stakeout target ${c.first}, ${c.second}, $z (${s?.kind ?: "no snap"})")
            state.stakeout = StakeState(DrawingPoint(c.first, c.second, z), s?.kind)
        }
    }

    /** The imported point nearest a tap, within a finger's reach (null: none). */
    private fun importedAt(v: Viewer, x: Float, y: Float): ImportedPoint? {
        val screen = v.screen() ?: return null
        val reach = 24 * activity.resources.displayMetrics.density
        var best: ImportedPoint? = null
        var bestD = Double.MAX_VALUE
        for (p in state.imported) {
            val vp = v.viewPointOf(p.x, p.y) ?: continue
            val (px, py) = screen.toPixel(vp.first, vp.second)
            val d = hypot(px - x, py - y)
            if (d <= reach && d < bestD) {
                best = p
                bestD = d
            }
        }
        return best
    }

    /** The drawing's recorded points (call off the main thread: a file read). */
    fun loadRecorded(drawing: DrawingKey): List<RecordedPoint> = log.load(drawing)

    fun record(number: String, code: String) {
        val key = state.drawingKey ?: return
        val f = state.position.fix ?: return
        val here = state.position.here ?: return
        val grid = state.gridMap().point(here.point)
        val p = RecordedPoint(number.trim(), code.trim(), here.point, grid, f.lat, f.lon, f.accuracy, f.timeMillis)
        state.sheet = null
        fileWorker.execute {
            val r = runCatching { log.append(key, p) }
            activity.runOnUiThread {
                r.onSuccess {
                    if (state.drawingKey == key) state.recorded = state.recorded + p
                    Toast.makeText(activity, activity.getString(R.string.point_recorded, p.number, it.name), Toast.LENGTH_SHORT).show()
                }.onFailure {
                    Log.w(MainActivity.TAG, "point ${p.number} not recorded", it)
                    state.notice = Notice(activity.getString(R.string.point_not_recorded, it.message ?: activity.getString(R.string.unknown_error)), isError = true)
                }
            }
        }
    }
}

/**
 * A stakeout target's height for cut / fill: none in a flat drawing, and none
 * at exactly 0 (an entity drawn flat in a drawing with heights elsewhere; a
 * real design height of 0.000 is rare next to that).
 */
internal fun targetHeight(z: Double?, drawingHasHeights: Boolean): Double? =
    z?.takeIf { drawingHasHeights && it != 0.0 }

/** The difference `a − b` of two angles (radians) in (−π, π]. */
internal fun angleBetween(a: Double, b: Double): Double {
    var d = (a - b) % (2 * Math.PI)
    if (d > Math.PI) d -= 2 * Math.PI
    if (d <= -Math.PI) d += 2 * Math.PI
    return d
}
