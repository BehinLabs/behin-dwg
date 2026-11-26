package ir.behinlabs.cadviewer

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothSocket
import android.bluetooth.BluetoothManager
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import java.io.BufferedReader
import java.io.IOException
import java.io.InputStreamReader
import java.util.Locale
import java.util.concurrent.atomic.AtomicBoolean

/** The Serial Port Profile an external GNSS receiver speaks. */
private val SPP_UUID = java.util.UUID.fromString("00001101-0000-1000-8000-00805F9B34FB")

/**
 * A rough horizontal accuracy for an NMEA fix: its HDOP times a typical
 * metres-per-DOP. The receiver's own estimate is better when it sends one
 * (some do in proprietary sentences); HDOP alone is what NMEA 0183 gives.
 */
internal const val NMEA_HDOP_METRES = 4.0

/** Whether a sentence's checksum (the XOR of the bytes between `$` and `*`) is right. */
internal fun nmeaChecksumValid(sentence: String): Boolean {
    val s = sentence.trim().removePrefix("$")
    val i = s.indexOf('*')
    if (i < 0) return false
    val body = s.substring(0, i)
    val given = s.substring(i + 1).take(2).toIntOrNull(16) ?: return false
    var sum = 0
    for (c in body) sum = sum xor c.code
    return sum == given
}

/** `ddmm.mmmm` and its hemisphere as degrees; null when it does not read. */
internal fun nmeaCoordinate(value: String, hemisphere: String): Double? {
    val v = value.trim()
    val h = hemisphere.trim().uppercase(Locale.US)
    if (v.isBlank() || v.startsWith("-") || v.startsWith("+")) return null
    val sign = when (h) {
        "N", "E" -> 1.0
        "S", "W" -> -1.0
        else -> return null
    }
    // The whole degrees are the digits left of the minute's decimal point: dd for latitude, ddd for longitude.
    val dot = v.indexOf('.')
    val degDigits = if (dot >= 0) dot - 2 else v.length - 2
    if (degDigits <= 0) return null
    val deg = v.substring(0, degDigits).toDoubleOrNull() ?: return null
    val min = v.substring(degDigits).toDoubleOrNull() ?: return null
    if (deg < 0 || min < 0 || min >= 60.0) return null
    val out = sign * (deg + min / 60.0)
    return out.takeIf { it.isFinite() }
}

/**
 * A fix from an NMEA `GGA` (position, height, HDOP) or `RMC` (position,
 * course) sentence, stamped on arrival; null for other sentences, an
 * invalid one, or no fix (a GGA of quality 0, an RMC marked void).
 */
internal fun parseNmea(sentence: String, nowMillis: Long): Fix? =
    parseNmeaTagged(sentence, nowMillis)?.first

internal fun parseNmeaTagged(sentence: String, nowMillis: Long): Pair<Fix, Boolean>? {
    val s = sentence.trim()
    if (!s.startsWith("$") || !nmeaChecksumValid(s)) return null
    val fields = s.removePrefix("$").substringBefore('*').split(',')
    val talker = fields.getOrNull(0)?.uppercase(Locale.US) ?: return null
    return when {
        talker.endsWith("GGA") -> parseGga(fields, nowMillis)?.let { it to false }
        talker.endsWith("RMC") -> parseRmc(fields, nowMillis)?.let { it to true }
        else -> null
    }
}

/**
 * Combines complementary NMEA sentences (`GGA` carries height and HDOP;
 * `RMC` carries speed and course) so alternating sentences from one receiver
 * do not wipe out each other's fields.
 */
internal class NmeaCombiner {
    private var lastGga: Fix? = null
    private var lastRmc: Fix? = null

    fun accept(sentence: String, nowMillis: Long): Fix? {
        val (fix, isRmc) = parseNmeaTagged(sentence, nowMillis) ?: return null
        if (isRmc) {
            lastRmc = fix
            val gga = lastGga?.takeIf { nowMillis - it.timeMillis <= FIX_STALE_MS }
            return if (gga == null) fix else fix.copy(mslAltitude = gga.mslAltitude, accuracy = gga.accuracy)
        }
        lastGga = fix
        val rmc = lastRmc?.takeIf { nowMillis - it.timeMillis <= FIX_STALE_MS }
        return if (rmc == null) fix else fix.copy(bearing = rmc.bearing, speed = rmc.speed)
    }
}

private fun parseGga(f: List<String>, nowMillis: Long): Fix? {
    // $GPGGA,time,lat,N/S,lon,E/W,quality,hdop,alt,M,geoid,M,diff,ref*cs
    val quality = f.getOrNull(6)?.toIntOrNull() ?: return null
    if (quality == 0) return null
    val lat = nmeaCoordinate(f.getOrNull(2).orEmpty(), f.getOrNull(3).orEmpty()) ?: return null
    val lon = nmeaCoordinate(f.getOrNull(4).orEmpty(), f.getOrNull(5).orEmpty()) ?: return null
    val alt = f.getOrNull(9)?.toDoubleOrNull()
    val hdop = f.getOrNull(8)?.toDoubleOrNull()
    return Fix(
        lat = lat, lon = lon,
        mslAltitude = alt,
        accuracy = hdop?.takeIf { it > 0 }?.let { it * NMEA_HDOP_METRES },
        timeMillis = nowMillis,
        provider = "bt",
    )
}

private fun parseRmc(f: List<String>, nowMillis: Long): Fix? {
    // $GPRMC,time,A/V,lat,N/S,lon,E/W,speed,course,date,...*cs
    if (f.getOrNull(2) != "A") return null
    val lat = nmeaCoordinate(f.getOrNull(3).orEmpty(), f.getOrNull(4).orEmpty()) ?: return null
    val lon = nmeaCoordinate(f.getOrNull(5).orEmpty(), f.getOrNull(6).orEmpty()) ?: return null
    val course = f.getOrNull(8)?.toDoubleOrNull()?.takeIf { it.isFinite() }
    val speed = f.getOrNull(7)?.toDoubleOrNull()?.let { it * 0.514444 }?.takeIf { it.isFinite() }
    return Fix(
        lat = lat, lon = lon,
        bearing = course,
        speed = speed,
        timeMillis = nowMillis,
        provider = "bt",
    )
}

/**
 * The position from an external GNSS receiver over Bluetooth: it speaks NMEA
 * (the Serial Port Profile), and each position sentence becomes a fix. The
 * device is one the user paired and picked in Settings.
 */
class NmeaFixSource(private val device: BluetoothDevice) : FixSource {
    private val main = Handler(Looper.getMainLooper())
    @Volatile private var reader: Thread? = null
    @Volatile private var socket: BluetoothSocket? = null
    @Volatile private var cancelled: AtomicBoolean = AtomicBoolean(false)

    @SuppressLint("MissingPermission")
    override fun start(onFix: (Fix) -> Unit, onError: (Throwable) -> Unit) {
        stop()
        val sessionStop = AtomicBoolean(false)
        cancelled = sessionStop
        val s = try {
            device.createRfcommSocketToServiceRecord(SPP_UUID)
        } catch (e: SecurityException) {
            Log.w(MainActivity.TAG, "bluetooth permission missing", e)
            main.post { if (!sessionStop.get()) onError(e) }
            return
        } catch (e: IOException) {
            main.post { if (!sessionStop.get()) onError(e) }
            return
        }
        // Keep the socket before connect() so stop() can unblock a pending connection.
        socket = s
        val combiner = NmeaCombiner()
        val t = Thread {
            try {
                s.connect()
                if (sessionStop.get()) return@Thread
                Log.i(MainActivity.TAG, "GNSS receiver ${device.address} connected")
                BufferedReader(InputStreamReader(s.inputStream)).use { r ->
                    while (!sessionStop.get() && !Thread.currentThread().isInterrupted) {
                        val line = r.readLine() ?: break
                        val fix = combiner.accept(line, System.currentTimeMillis()) ?: continue
                        main.post { if (!sessionStop.get()) onFix(fix) }
                    }
                }
                if (!sessionStop.get()) {
                    main.post { if (!sessionStop.get()) onError(IOException("receiver disconnected")) }
                }
            } catch (e: Exception) {
                if (!sessionStop.get() && !Thread.currentThread().isInterrupted) {
                    main.post { if (!sessionStop.get()) onError(e) }
                }
            } finally {
                runCatching { s.close() }
            }
        }
        reader = t
        t.start()
    }

    override fun stop() {
        cancelled.set(true)
        reader?.interrupt()
        reader = null
        runCatching { socket?.close() }
        socket = null
    }
}

/** The paired devices, named ones first (the caller holds the Bluetooth permission). */
@SuppressLint("MissingPermission")
internal fun bondedDevices(context: Context): List<BluetoothDevice> {
    val adapter = (context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager)?.adapter
        ?: return emptyList()
    return runCatching { adapter.bondedDevices.toList() }.getOrDefault(emptyList())
        .sortedBy { it.name ?: it.address }
}

/** The paired device a settings address names (the caller holds the Bluetooth permission). */
@SuppressLint("MissingPermission")
internal fun bondedDevice(context: Context, address: String): BluetoothDevice? {
    if (address.isBlank()) return null
    val adapter = (context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager)?.adapter ?: return null
    return runCatching { adapter.bondedDevices.firstOrNull { it.address == address } }.getOrNull()
}
