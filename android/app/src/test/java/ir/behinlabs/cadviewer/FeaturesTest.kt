package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import uniffi.dwg_android.SnapKind

/** The new features' pure logic: points files, tracks, NMEA, kept measurements, the map source. */
class FeaturesTest {
    @get:Rule
    val tmp = TemporaryFolder()

    // ---- imported points (CSV, GPX, KML) ----

    @Test fun csvWithoutHeaderReadsAsPnezd() {
        val f = parseImportedCsv("1,1000,2000,5,Fence\n2,1002,2004,,\n")!!
        assertFalse(f.geodetic)
        assertEquals(2, f.points.size)
        assertEquals("1000.0", f.points[0].north.toString())
        assertEquals("2000.0", f.points[0].east.toString())
        assertEquals(5.0, f.points[0].z!!, 1e-9)
        assertEquals("Fence", f.points[0].code)
        assertNull(f.points[1].z)
    }

    @Test fun csvHeaderNamesTheColumns() {
        val f = parseImportedCsv("Point,North,East,Elev,Code\nA,1,2,3,wall\nB,4,5,,\n")!!
        assertEquals(2, f.points.size)
        assertEquals("A", f.points[0].number)
        assertEquals(4.0, f.points[1].north!!, 1e-9)
        assertEquals("wall", f.points[0].code)
        assertNull(f.points[1].z)
    }

    @Test fun csvHeaderNameAndElevationDoNotStealNorthAndEast() {
        val f = parseImportedCsv("\uFEFFName,North,East,Elevation,Code\np1,100,200,15,curb\n")!!
        assertFalse(f.geodetic)
        assertEquals(1, f.points.size)
        assertEquals("p1", f.points[0].number)
        assertEquals(100.0, f.points[0].north!!, 1e-9)
        assertEquals(200.0, f.points[0].east!!, 1e-9)
        assertEquals(15.0, f.points[0].z!!, 1e-9)
        assertEquals("curb", f.points[0].code)

        val g = parseImportedCsv("Number;Elevation;East;North\n7;12.5;300;400\n")!!
        assertEquals("7", g.points[0].number)
        assertEquals(400.0, g.points[0].north!!, 1e-9)
        assertEquals(300.0, g.points[0].east!!, 1e-9)
        assertEquals(12.5, g.points[0].z!!, 1e-9)
    }

    @Test fun csvCommaDecimalWithoutHeaderReadsAsPnezd() {
        val f = parseImportedCsv("1;1000,5;2000,25;5,5;Fence\n")!!
        assertEquals(1, f.points.size)
        assertEquals("1", f.points[0].number)
        assertEquals(1000.5, f.points[0].north!!, 1e-9)
        assertEquals(2000.25, f.points[0].east!!, 1e-9)
        assertEquals(5.5, f.points[0].z!!, 1e-9)
    }

    @Test fun csvWithLatLonColumnsIsGeodetic() {
        val f = parseImportedCsv("Name;Lat;Lon\np1;35.5;51.0\n")!!
        assertTrue(f.geodetic)
        assertEquals(51.0, f.points[0].lon!!, 1e-9)
        assertEquals(35.5, f.points[0].lat!!, 1e-9)
    }

    @Test fun gpxWaypointsRead() {
        val f = parseImportedPoints(
            """<gpx><wpt lat="35.5" lon="51.0"><name>p1</name><ele>10.5</ele><desc>corner</desc></wpt></gpx>""",
        )!!
        assertTrue(f.geodetic)
        assertEquals(1, f.points.size)
        assertEquals("p1", f.points[0].number)
        assertEquals(10.5, f.points[0].z!!, 1e-9)
        assertEquals("corner", f.points[0].code)
    }

    @Test fun kmlPlacemarksRead() {
        val f = parseImportedPoints(
            """<?xml version="1.0"?><kml><Document><Placemark><name>k1</name>
               <Point><coordinates>51.0,35.5,10</coordinates></Point></Placemark></Document></kml>""",
        )!!
        assertTrue(f.geodetic)
        assertEquals(35.5, f.points[0].lat!!, 1e-9)
        assertEquals(51.0, f.points[0].lon!!, 1e-9)
        assertEquals(10.0, f.points[0].z!!, 1e-9)
    }

    @Test fun aFileWithoutPointsIsRefused() {
        assertNull(parseImportedPoints("nothing here"))
        assertNull(parseImportedCsv(""))
        assertNull(parseImportedPoints("<gpx></gpx>"))
    }

    @Test fun importedPointsKeepToTheFile() {
        val dir = tmp.newFolder()
        val key = DrawingKey("plan.dwg", "u1")
        val log = ImportedPointsLog(dir)
        val points = listOf(
            ImportedPoint("1", "fence", 5.0, 10.0, 20.0, 35.5, 51.0),
            ImportedPoint("2", "", null, 12.0, 24.0, null, null),
        )
        log.save(key, points)
        assertEquals(points, log.load(key))
        log.save(key, emptyList())
        assertEquals(emptyList<ImportedPoint>(), log.load(key))
    }

    // ---- track ----

    private fun track(time: Long, lat: Double, lon: Double) =
        TrackPoint(time, lat, lon, null, 1.0, 2.0)

    @Test fun aTrackKeepsMovedOrPatientFixes() {
        val t0 = track(0, 35.500000, 51.000000)
        // Standing still adds nothing until five seconds pass.
        assertFalse(trackWantsPoint(t0, 35.500000, 51.000000, 4_999))
        assertTrue(trackWantsPoint(t0, 35.500000, 51.000000, 5_000))
        // About three metres east joins at once.
        assertTrue(trackWantsPoint(t0, 35.500000, 51.000030, 1_000))
        assertTrue(trackWantsPoint(null, 35.0, 51.0, 0))
    }

    @Test fun trackCsvRoundTrips() {
        val p = TrackPoint(1_700_000_000_000, 35.5, 51.25, 12.5, 3.0, 4.0)
        assertEquals(p, parseTrackRow(trackCsvRow(p)))
        val unplaced = TrackPoint(1_700_000_003_000, 35.5, 51.0, null, null, null)
        assertEquals(unplaced, parseTrackRow(trackCsvRow(unplaced)))
    }

    @Test fun gpxCarriesTheTrack() {
        val gpx = gpxText("site&<plan>", listOf(TrackPoint(1, 35.5, 51.25, 12.5, null, null)))
        assertTrue(gpx.contains("""<trkpt lat="35.500000000" lon="51.250000000">"""))
        assertTrue(gpx.contains("<ele>12.5000</ele>"))
        assertTrue(gpx.contains("site&amp;&lt;plan&gt;"))
        assertFalse(gpx.contains("site&<plan>"))
        assertEquals(0, gpxText("x", emptyList()).split("<trkpt").size - 1)
    }

    // ---- NMEA ----

    @Test fun nmeaChecksumGuardsSentences() {
        assertTrue(nmeaChecksumValid("\$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*47"))
        assertFalse(nmeaChecksumValid("\$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*48"))
        assertFalse(nmeaChecksumValid("GPGGA,123519*47"))
    }

    @Test fun ggaBecomesAFix() {
        val f = parseNmea("\$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*47", 1L)!!
        // 48°07.038' is 48.1173; the height is above mean sea level.
        assertEquals(48.1173, f.lat, 1e-9)
        assertEquals(11.516666666, f.lon, 1e-6)
        assertEquals(545.4, f.mslAltitude!!, 1e-9)
        assertEquals(0.9 * NMEA_HDOP_METRES, f.accuracy!!, 1e-9)
        assertEquals("bt", f.provider)
        assertFalse(f.ellipsoidal)
    }

    @Test fun rmcBecomesAFixWithCourse() {
        val f = parseNmea("\$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A", 1L)!!
        assertEquals(84.4, f.bearing!!, 1e-9)
        assertEquals(22.4 * 0.514444, f.speed!!, 1e-9)
    }

    @Test fun sentencesWithoutAFixGiveNone() {
        // Quality 0: no fix. RMC void. Other sentences pass by.
        assertNull(parseNmea("\$GPGGA,123519,4807.038,N,01131.000,E,0,08,0.9,545.4,M,46.9,M,,*46", 1L))
        assertNull(parseNmea("\$GPRMC,123519,V,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*7D", 1L))
        assertNull(parseNmea("\$GPGSA,A,3,04,05,,09,12,,,24,,,,,2.5,1.3,2.1*39", 1L))
    }

    @Test fun aSouthernWestPositionReadsNegative() {
        val f = parseNmea("\$GPGGA,123519,3345.6,S,07015.2,W,1,08,0.9,10.0,M,46.9,M,,*7D", 1L)!!
        assertEquals(-33.76, f.lat, 1e-9)
        assertEquals(-70.2533333, f.lon, 1e-6)
        assertNull(nmeaCoordinate("4807.038", ""))
        assertNull(nmeaCoordinate("-4807.038", "N"))
    }

    @Test fun ggaAndRmcCombineWithoutLosingAltitudeOrCourse() {
        val c = NmeaCombiner()
        val f1 = c.accept("\$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*47", 1_000L)!!
        assertEquals(545.4, f1.mslAltitude!!, 1e-9)
        assertEquals(0.9 * NMEA_HDOP_METRES, f1.accuracy!!, 1e-9)
        // RMC arrives next: bearing & speed are added while GGA's altitude & accuracy remain.
        val f2 = c.accept("\$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A", 1_100L)!!
        assertEquals(545.4, f2.mslAltitude!!, 1e-9)
        assertEquals(0.9 * NMEA_HDOP_METRES, f2.accuracy!!, 1e-9)
        assertEquals(84.4, f2.bearing!!, 1e-9)
        assertEquals(22.4 * 0.514444, f2.speed!!, 1e-9)
        // Next GGA keeps recent RMC bearing & speed too.
        val f3 = c.accept("\$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*47", 2_000L)!!
        assertEquals(84.4, f3.bearing!!, 1e-9)
        // After FIX_STALE_MS without GGA, stale altitude/accuracy expire.
        val f4 = c.accept("\$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A", 2_000L + FIX_STALE_MS + 1)!!
        assertNull(f4.mslAltitude)
        assertNull(f4.accuracy)
    }

    // ---- kept measurements ----

    @Test fun keptMeasuresRoundTrip() {
        val m = SavedMeasure(
            MeasureMode.Distance,
            listOf(MeasurePoint(1.0, 2.0, kind = SnapKind.END, z = 5.0), MeasurePoint(3.0, 4.0)),
        )
        assertEquals(m, parseSavedMeasureRow(savedMeasureRow(m)))
        val area = SavedMeasure(MeasureMode.Area, listOf(MeasurePoint(0.0, 0.0), MeasurePoint(4.0, 0.0), MeasurePoint(4.0, 3.0)))
        assertEquals(area, parseSavedMeasureRow(savedMeasureRow(area)))
        // An incomplete one is not kept.
        assertNull(parseSavedMeasureRow("distance;1.0,2.0,,"))
        assertNull(parseSavedMeasureRow("bogus;1.0,2.0,,;3.0,4.0,,"))
    }

    @Test fun keptMeasuresKeepToTheFile() {
        val dir = tmp.newFolder()
        val key = DrawingKey("plan.dwg", "u2")
        val store = MeasureStore(dir)
        val measures = listOf(SavedMeasure(MeasureMode.Angle, listOf(MeasurePoint(0.0, 0.0), MeasurePoint(1.0, 0.0), MeasurePoint(1.0, 1.0))))
        store.save(key, measures)
        assertEquals(measures, store.load(key))
        store.save(key, emptyList())
        assertEquals(emptyList<SavedMeasure>(), store.load(key))
    }

    // ---- MBTiles source ----

    @Test fun anMbtilesChoiceHasAStableSourceKey() {
        val prefs = BasemapPrefs(provider = BasemapProvider.Mbtiles, mbtilesName = "city.mbtiles")
        assertEquals("mbtiles:city.mbtiles", prefs.template())
        assertNull(BasemapPrefs(provider = BasemapProvider.Mbtiles).template())
        assertEquals(OSM_TEMPLATE, BasemapPrefs().template())
    }

    // ---- xml escape (GPX names) ----

    @Test fun xmlEscapeEscapesTheMarkedUp() {
        assertEquals("a&amp;b&lt;c&gt;&quot;d&quot;", xmlEscape("a&b<c>\"d\""))
    }
}
