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

    private val log by lazy { PointLog(File(activity.getExternalFilesDir(null) ?: activity.filesDir, "points")) }

    private val permission = activity.registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { granted ->
        if (granted.values.any { it }) {
            start()
        } else {
            Log.i(MainActivity.TAG, "location permission refused")
            state.position = PositionState(error = activity.getString(R.string.position_permission_denied))
        }
    }

    private fun permitted() = fixedFix != null || listOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)
        .any { ContextCompat.checkSelfPermission(activity, it) == PackageManager.PERMISSION_GRANTED }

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
        val s = fixedFix?.let(::FixedFixSource) ?: SystemFixSource(activity)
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

    private fun onFix(f: Fix) {
        val p = state.position
        if (!p.on || !preferFix(p.fix, f)) return
        val here = place(f)
        val next = p.copy(fix = f, here = here, error = null)
        state.position = next.copy(heading = heading(next) ?: p.heading)
        follow()
    }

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

    /** A tap chooses the target: the snap there, else the point under the finger. */
    private fun pickTarget(x: Float, y: Float) {
        val v = viewer()
        v.snapPoint(x, y) { s ->
            if (state.stakeout == null) return@snapPoint
            val c = s?.coordinate ?: v.coordinateAt(x, y) ?: return@snapPoint
            val z = targetHeight(s?.z, state.is3d)
            Log.i(MainActivity.TAG, "stakeout target ${c.first}, ${c.second}, $z (${s?.kind ?: "no snap"})")
            state.stakeout = StakeState(DrawingPoint(c.first, c.second, z), s?.kind)
        }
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
        thread {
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
