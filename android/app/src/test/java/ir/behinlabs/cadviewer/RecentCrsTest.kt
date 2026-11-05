package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Test

class RecentCrsTest {
    /** Stands in for the native `resolveCrs`: codes and one Autodesk name, as `EPSG:n`. */
    private val resolve: CrsResolver = { t ->
        when {
            t.equals("UTM84-39N", ignoreCase = true) -> "EPSG:32639"
            t.startsWith('+') -> t
            else -> t.substringAfter(':').trim().takeIf { d -> d.isNotEmpty() && d.all { it.isDigit() } }
                ?.let { "EPSG:$it" }
        }
    }

    @Test fun aNewOneGoesFirstCanonical() {
        assertEquals(listOf("EPSG:4326", "EPSG:32639"), withRecentCrs(listOf("EPSG:32639"), " 4326 ", resolve))
    }

    @Test fun anotherSpellingOfTheSameSystemMovesItUpWithoutACopy() {
        val r = withRecentCrs(listOf("EPSG:4326", "EPSG:32639", "EPSG:3857"), "UTM84-39N", resolve)
        assertEquals(listOf("EPSG:32639", "EPSG:4326", "EPSG:3857"), r)
    }

    @Test fun theOldestFallsOffPastTheCap() {
        val full = (1..RECENT_CRS_MAX).map { "EPSG:$it" }
        val r = withRecentCrs(full, "9999", resolve)
        assertEquals(RECENT_CRS_MAX, r.size)
        assertEquals("EPSG:9999", r.first())
        assertEquals("EPSG:${RECENT_CRS_MAX - 1}", r.last())
    }

    @Test fun blankOrUnknownChangesNothing() {
        val r = listOf("EPSG:32639")
        assertEquals(r, withRecentCrs(r, "  ", resolve))
        assertEquals(r, withRecentCrs(r, "no such system", resolve))
    }

    @Test fun storedSpellingsCollapseToOnePerSystem() {
        // What an earlier build saved: the text as typed.
        val saved = listOf("32639", "EPSG:4326", "epsg:32639", "UTM84-39N", "junk", "4326")
        assertEquals(listOf("EPSG:32639", "EPSG:4326"), distinctCrs(saved, resolve))
    }

    @Test fun distinctKeepsAtMostTheCap() {
        val many = (1..RECENT_CRS_MAX + 3).map { "$it" }
        assertEquals(RECENT_CRS_MAX, distinctCrs(many, resolve).size)
    }
}
