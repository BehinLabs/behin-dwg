package ir.behinlabs.cadviewer

import android.annotation.SuppressLint
import android.content.Context
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.os.Build
import android.os.Bundle
import android.os.Looper
import android.util.Log
import java.util.Locale

/**
 * One position of the device: WGS 84 degrees, heights in metres, the
 * horizontal accuracy as a radius (68%, metres), the course over the ground
 * (degrees from true north) when moving.
 */
data class Fix(
    val lat: Double,
    val lon: Double,
    /** Height above the ellipsoid (m). */
    val altitude: Double? = null,
    /** Height above mean sea level (m), when the system says (Android 14+). */
    val mslAltitude: Double? = null,
    val accuracy: Double? = null,
    val verticalAccuracy: Double? = null,
    val bearing: Double? = null,
    /** m/s. */
    val speed: Double? = null,
    val timeMillis: Long = 0,
    val provider: String = "",
) {
    /** The height to compare with the drawing's: above sea level when known, else the ellipsoid's. */
    val height: Double? get() = mslAltitude ?: altitude

    /** Whether [height] is above the ellipsoid (tens of metres off sea level). */
    val ellipsoidal: Boolean get() = mslAltitude == null && altitude != null
}

/** Where fixes come from: the system's location, or a fixed one for testing. */
interface FixSource {
    /** Starts sending fixes to `onFix` (main thread); `onError` when it cannot. */
    fun start(onFix: (Fix) -> Unit, onError: (Throwable) -> Unit)

    fun stop()
}

/** Fixes older than this give way to any newer one, however rough. */
internal const val FIX_STALE_MS = 10_000L

/**
 * Whether `next` should replace `current`: a newer fix that is not much
 * rougher, or any newer fix once `current` is stale. GPS and network fixes
 * arrive mixed; a coarse network fix must not throw a good GPS one away.
 */
internal fun preferFix(current: Fix?, next: Fix): Boolean {
    if (current == null) return true
    val age = next.timeMillis - current.timeMillis
    if (age < 0) return false
    if (age > FIX_STALE_MS) return true
    val (a, b) = (current.accuracy ?: Double.MAX_VALUE) to (next.accuracy ?: Double.MAX_VALUE)
    // Same source, or no worse than half again as rough.
    return next.provider == current.provider || b <= a * 1.5
}

/**
 * A fix written `lat,lon[,height[,accuracy[,course]]]` (degrees, metres), as
 * the debug `--es fix` extra takes it; a course moves it at walking pace (a
 * heading without a compass). Null when it does not read.
 */
internal fun parseDebugFix(text: String, nowMillis: Long): Fix? {
    val parts = text.split(',').map { it.trim() }
    if (parts.size !in 2..5) return null
    val n = parts.map { it.toDoubleOrNull() ?: return null }
    if (!n.all { it.isFinite() } || n[0] !in -90.0..90.0 || n[1] !in -180.0..180.0) return null
    return Fix(
        lat = n[0], lon = n[1],
        mslAltitude = n.getOrNull(2),
        accuracy = n.getOrNull(3) ?: 1.0,
        bearing = n.getOrNull(4),
        speed = n.getOrNull(4)?.let { 1.0 },
        timeMillis = nowMillis,
        provider = "debug",
    )
}

internal fun Location.toFix(): Fix = Fix(
    lat = latitude,
    lon = longitude,
    altitude = if (hasAltitude()) altitude else null,
    mslAltitude = if (Build.VERSION.SDK_INT >= 34 && hasMslAltitude()) mslAltitudeMeters else null,
    accuracy = if (hasAccuracy()) accuracy.toDouble() else null,
    verticalAccuracy = if (Build.VERSION.SDK_INT >= 26 && hasVerticalAccuracy()) verticalAccuracyMeters.toDouble() else null,
    bearing = if (hasBearing()) bearing.toDouble() else null,
    speed = if (hasSpeed()) speed.toDouble() else null,
    timeMillis = time,
    provider = provider.orEmpty(),
)

/**
 * The system's location: the fused provider where there is one (Android 12+),
 * else GPS and the network together ([preferFix] picks between them). The
 * caller holds the location permission.
 */
class SystemFixSource(context: Context) : FixSource {
    private val manager = context.getSystemService(Context.LOCATION_SERVICE) as LocationManager
    private var listener: LocationListener? = null

    @SuppressLint("MissingPermission")
    override fun start(onFix: (Fix) -> Unit, onError: (Throwable) -> Unit) {
        stop()
        val l = object : LocationListener {
            override fun onLocationChanged(location: Location) = onFix(location.toFix())

            // Needed below API 29, where these are abstract.
            @Deprecated("Deprecated in Java")
            override fun onStatusChanged(provider: String?, status: Int, extras: Bundle?) {}
            override fun onProviderEnabled(provider: String) {}
            override fun onProviderDisabled(provider: String) {}
        }
        val all = runCatching { manager.getProviders(true) }.getOrDefault(emptyList())
        val fused = Build.VERSION.SDK_INT >= 31 && LocationManager.FUSED_PROVIDER in all
        val providers = if (fused) {
            listOf(LocationManager.FUSED_PROVIDER)
        } else {
            all.filter { it == LocationManager.GPS_PROVIDER || it == LocationManager.NETWORK_PROVIDER }
        }
        if (providers.isEmpty()) {
            onError(IllegalStateException("no location provider is on"))
            return
        }
        try {
            for (p in providers) {
                manager.requestLocationUpdates(p, UPDATE_MS, 0f, l, Looper.getMainLooper())
                // Something to show at once, if it is recent.
                manager.getLastKnownLocation(p)?.takeIf { System.currentTimeMillis() - it.time < FIX_STALE_MS }
                    ?.let { onFix(it.toFix()) }
            }
            listener = l
            Log.i(MainActivity.TAG, "location from ${providers.joinToString()}")
        } catch (e: SecurityException) {
            Log.w(MainActivity.TAG, "location permission missing", e)
            runCatching { manager.removeUpdates(l) }
            onError(e)
        } catch (e: IllegalArgumentException) {
            Log.w(MainActivity.TAG, "location provider refused", e)
            runCatching { manager.removeUpdates(l) }
            onError(e)
        }
    }

    override fun stop() {
        val l = listener ?: return
        listener = null
        runCatching { manager.removeUpdates(l) }.onFailure { Log.w(MainActivity.TAG, "location updates not removed", it) }
    }

    private companion object {
        const val UPDATE_MS = 1000L
    }
}

/** Always the same fix, once a second (testing: `--es fix lat,lon[,h[,acc[,course]]]` in a debug build). */
class FixedFixSource(private val fix: Fix) : FixSource {
    private val handler = android.os.Handler(Looper.getMainLooper())
    private var tick: Runnable? = null

    override fun start(onFix: (Fix) -> Unit, onError: (Throwable) -> Unit) {
        stop()
        val r = object : Runnable {
            override fun run() {
                onFix(fix.copy(timeMillis = System.currentTimeMillis()))
                handler.postDelayed(this, 1000)
            }
        }
        tick = r
        handler.post(r)
    }

    override fun stop() {
        tick?.let(handler::removeCallbacks)
        tick = null
    }
}

/** "GPS ±3.2 m" style: the source and its accuracy. */
internal fun fixQuality(f: Fix): String {
    val acc = f.accuracy?.let { String.format(Locale.US, " ±%.1f m", it) }.orEmpty()
    return f.provider.uppercase(Locale.US) + acc
}
