package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Test

class RecentFilesTest {
    private fun f(n: String, fav: Boolean = false) = RecentFile("$n.dwg", "content://$n", fav)

    @Test
    fun openingMovesToFrontWithoutDuplicates() {
        val r = withRecentFile(listOf(f("a"), f("b")), "b.dwg", "content://b")
        assertEquals(listOf("b", "a"), r.map { it.uri.removePrefix("content://") })
    }

    @Test
    fun reopeningKeepsTheStar() {
        val r = withRecentFile(listOf(f("a"), f("b", fav = true)), "b.dwg", "content://b")
        assertEquals(true, r.first().favorite)
    }

    @Test
    fun capDropsOldOthersButNeverFavorites() {
        val old = listOf(f("a", fav = true)) + (1..4).map { f("x$it") }
        val r = withRecentFile(old, "n.dwg", "content://n", max = 3)
        assertEquals(listOf("n", "a", "x1", "x2"), r.map { it.uri.removePrefix("content://") })
    }

    @Test
    fun unstarringOverTheCapDrops() {
        val old = (1..3).map { f("x$it") } + f("a", fav = true)
        val r = toggledFavorite(old, "content://a", max = 3)
        assertEquals(3, r.size)
        assertEquals(false, r.any { it.uri == "content://a" })
    }

    @Test
    fun favoritesAreTheStarredOnesInOrder() {
        val r = favoritesOf(listOf(f("a"), f("b", fav = true), f("c", fav = true)))
        assertEquals(listOf("b", "c"), r.map { it.uri.removePrefix("content://") })
    }

    @Test
    fun openingRecordsTheTimeAndSize() {
        val r = withRecentFile(listOf(f("a")), "a.dwg", "content://a", openedAt = 1_700_000_000_000, size = 4096)
        assertEquals(RecentFile("a.dwg", "content://a", false, 1_700_000_000_000, 4096), r.single())
    }

    @Test
    fun anOlderListStillReads() {
        // The first format: star, uri, name (no time or size).
        assertEquals(listOf(RecentFile("a.dwg", "content://a", true)), decodeRecent("1\tcontent://a\ta.dwg"))
    }

    @Test
    fun theSubtitleNamesWhatIsKnown() {
        assertEquals("Nov 5, 9:46 PM · 1.2 MB", recentSubtitle("Nov 5, 9:46 PM", "1.2 MB"))
        assertEquals("1.2 MB", recentSubtitle(null, "1.2 MB"))
        assertEquals("", recentSubtitle(null, null))
    }

    @Test
    fun forgetAndUnknownToggle() {
        val l = listOf(f("a"), f("b"))
        assertEquals(listOf(f("b")), withoutRecentFile(l, "content://a"))
        assertEquals(l, toggledFavorite(l, "content://zzz"))
    }

    @Test
    fun forgettingAFavoriteFromRecentKeepsItInFavorites() {
        val l = listOf(f("a", fav = true), f("b"))
        val r = withoutRecentFile(l, "content://a")
        assertEquals(listOf("b"), recentOf(r).map { it.uri.removePrefix("content://") })
        assertEquals(listOf("a"), favoritesOf(r).map { it.uri.removePrefix("content://") })
    }

    @Test
    fun reopeningAForgottenFavoriteListsItInRecentAgain() {
        val forgotten = withoutRecentFile(listOf(f("a", fav = true)), "content://a")
        val r = withRecentFile(forgotten, "a.dwg", "content://a")
        assertEquals(listOf("a"), recentOf(r).map { it.uri.removePrefix("content://") })
        assertEquals(true, r.single().favorite)
    }

    @Test
    fun unstarringAFavoriteNotInRecentDropsIt() {
        val forgotten = withoutRecentFile(listOf(f("a", fav = true), f("b")), "content://a")
        assertEquals(listOf(f("b")), toggledFavorite(forgotten, "content://a"))
    }

    @Test
    fun hiddenFavoritesDoNotCountAgainstTheRecentCap() {
        val hidden = withoutRecentFile(listOf(f("a", fav = true)), "content://a")
        val r = withRecentFile(hidden + f("x1"), "n.dwg", "content://n", max = 2)
        assertEquals(listOf("n", "a", "x1"), r.map { it.uri.removePrefix("content://") })
    }

    @Test
    fun aFavoriteHiddenFromRecentRoundTrips() {
        val l = withoutRecentFile(listOf(RecentFile("a.dwg", "content://a", true, 5, 6), f("b")), "content://a")
        assertEquals(l, decodeRecent(encodeRecent(l)))
        assertEquals(false, decodeRecent(encodeRecent(l)).first().inRecent)
    }

    @Test
    fun encodingRoundTripsAndSkipsBadEntries() {
        val l = listOf(RecentFile("a.dwg", "content://a", true, 5, 6), f("b"))
        assertEquals(l, decodeRecent(encodeRecent(l)))
        assertEquals(listOf(f("a")), decodeRecent("0\tcontent://a\t0\t0\ta.dwg\nbroken\n1\t\t0\t0\tno-uri\n1\tcontent://a\t0\t0\tdup"))
    }
}
