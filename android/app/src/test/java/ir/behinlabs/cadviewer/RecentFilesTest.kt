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
    fun favoritesAreListedFirst() {
        val r = listedRecent(listOf(f("a"), f("b", fav = true), f("c")))
        assertEquals(listOf("b", "a", "c"), r.map { it.uri.removePrefix("content://") })
    }

    @Test
    fun forgetAndUnknownToggle() {
        val l = listOf(f("a"), f("b"))
        assertEquals(listOf(f("b")), withoutRecentFile(l, "content://a"))
        assertEquals(l, toggledFavorite(l, "content://zzz"))
    }

    @Test
    fun encodingRoundTripsAndSkipsBadEntries() {
        val l = listOf(f("a", fav = true), f("b"))
        assertEquals(l, decodeRecent(encodeRecent(l)))
        assertEquals(listOf(f("a")), decodeRecent("0\tcontent://a\ta.dwg\nbroken\n1\t\tno-uri\n1\tcontent://a\tdup"))
    }
}
