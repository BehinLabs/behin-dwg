package ir.behinlabs.cadviewer

import android.content.Context
import android.hardware.GeomagneticField
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.util.Log
import android.view.Surface
import kotlin.math.abs

/**
 * The way the top of the screen points, in degrees from magnetic north, from
 * the rotation-vector sensor (the compass, fused with the gyroscope). Null
 * from [start] when the device has no such sensor (Waydroid): the course of a
 * moving fix stands in then.
 */
class CompassSource(context: Context, private val rotation: () -> Int) {
    private val sensors = context.getSystemService(Context.SENSOR_SERVICE) as SensorManager
    private val sensor: Sensor? = sensors.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR)
    private var listener: SensorEventListener? = null

    val available: Boolean get() = sensor != null

    /** Sends smoothed magnetic headings to `onHeading` (main thread); false without a sensor. */
    fun start(onHeading: (Double) -> Unit): Boolean {
        stop()
        val s = sensor ?: return false
        val m = FloatArray(9)
        val r = FloatArray(9)
        val o = FloatArray(3)
        var smoothed: Double? = null
        val l = object : SensorEventListener {
            override fun onSensorChanged(e: SensorEvent) {
                SensorManager.getRotationMatrixFromVector(m, e.values)
                // The screen's up, whichever way the device is turned.
                val (x, y) = when (rotation()) {
                    Surface.ROTATION_90 -> SensorManager.AXIS_Y to SensorManager.AXIS_MINUS_X
                    Surface.ROTATION_180 -> SensorManager.AXIS_MINUS_X to SensorManager.AXIS_MINUS_Y
                    Surface.ROTATION_270 -> SensorManager.AXIS_MINUS_Y to SensorManager.AXIS_X
                    else -> SensorManager.AXIS_X to SensorManager.AXIS_Y
                }
                if (!SensorManager.remapCoordinateSystem(m, x, y, r)) return
                SensorManager.getOrientation(r, o)
                val h = smoothAngle(smoothed, Math.toDegrees(o[0].toDouble()), HEADING_SMOOTHING)
                smoothed = h
                onHeading(h)
            }

            override fun onAccuracyChanged(sensor: Sensor, accuracy: Int) {
                if (accuracy <= SensorManager.SENSOR_STATUS_ACCURACY_LOW) Log.i(MainActivity.TAG, "compass needs calibrating ($accuracy)")
            }
        }
        if (!sensors.registerListener(l, s, SensorManager.SENSOR_DELAY_UI)) {
            Log.w(MainActivity.TAG, "compass not started")
            return false
        }
        listener = l
        return true
    }

    fun stop() {
        listener?.let(sensors::unregisterListener)
        listener = null
    }
}

/** How much of each new compass reading is taken (the rest is the last smoothed one). */
private const val HEADING_SMOOTHING = 0.2

/** `previous` moved `k` of the way to `next` the short way round, in [0, 360). */
internal fun smoothAngle(previous: Double?, next: Double, k: Double): Double {
    val n = normDegrees(next)
    if (previous == null) return n
    var d = n - previous
    while (d > 180) d -= 360
    while (d < -180) d += 360
    return normDegrees(previous + k * d)
}

/** Degrees in [0, 360). */
internal fun normDegrees(a: Double): Double = ((a % 360) + 360) % 360

/** The magnetic declination (degrees east) at a fix: magnetic → true north. */
internal fun declination(f: Fix): Double =
    GeomagneticField(f.lat.toFloat(), f.lon.toFloat(), (f.altitude ?: 0.0).toFloat(), f.timeMillis).declination.toDouble()

/** The course of a fix, when it moves fast enough for it to mean anything (degrees from true north). */
internal fun courseOf(f: Fix): Double? =
    f.bearing?.takeIf { (f.speed ?: 0.0) >= MIN_COURSE_SPEED && abs(it) <= 360 }

/** Below this speed (m/s, a slow walk) a fix's course is noise. */
private const val MIN_COURSE_SPEED = 0.7
