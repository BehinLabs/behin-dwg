package ir.behinlabs.cadviewer

import java.io.ByteArrayInputStream
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.io.InputStream
import java.nio.file.Files
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class BundledFontsTest {
    private val root: File = Files.createTempDirectory("shx-install").toFile()
    private val target = File(root, "shx")

    @After fun cleanUp() {
        root.deleteRecursively()
    }

    /** Assets from a map of name to content; counts the fonts opened. */
    private class Assets(val files: Map<String, String>) {
        var opened = 0
        fun open(name: String): InputStream {
            if (name != "index.txt") opened++
            val text = files[name] ?: throw FileNotFoundException("no asset $name")
            return ByteArrayInputStream(text.encodeToByteArray())
        }
    }

    private fun assets(vararg fonts: Pair<String, String>) = Assets(
        fonts.toMap() + ("index.txt" to fonts.joinToString("") { (n, c) -> "$n\t${c.length}\t0\n" }),
    )

    @Test fun copiesEveryListedFontAndTheIndex() {
        val a = assets("ROMANS.SHX" to "romans", "NASKH-C (2).SHX" to "naskh")
        assertEquals(Installed.COPIED, install(a::open, target))
        assertEquals("romans", File(target, "ROMANS.SHX").readText())
        assertEquals("naskh", File(target, "NASKH-C (2).SHX").readText())
        assertArrayEquals(a.files.getValue("index.txt").encodeToByteArray(), File(target, "index.txt").readBytes())
        assertFalse(File(root, "shx.new").exists())
    }

    @Test fun anInstalledCopyIsNotCopiedAgain() {
        install(assets("ROMANS.SHX" to "romans")::open, target)
        val again = assets("ROMANS.SHX" to "romans")
        assertEquals(Installed.CURRENT, install(again::open, target))
        assertEquals(0, again.opened)
    }

    @Test fun aChangedSetReplacesTheOldCopy() {
        install(assets("OLD.SHX" to "old", "ROMANS.SHX" to "romans")::open, target)
        assertEquals(Installed.COPIED, install(assets("ROMANS.SHX" to "romans v2")::open, target))
        assertFalse(File(target, "OLD.SHX").exists())
        assertEquals("romans v2", File(target, "ROMANS.SHX").readText())
    }

    @Test fun anInterruptedCopyIsRedone() {
        // A font is missing from the assets: the copy fails and leaves no index.
        val broken = Assets(mapOf("index.txt" to "A.SHX\t1\t0\nB.SHX\t1\t0\n", "A.SHX" to "a"))
        assertThrows(IOException::class.java) { install(broken::open, target) }
        assertFalse(File(target, "index.txt").exists())
        assertEquals(Installed.COPIED, install(assets("A.SHX" to "a", "B.SHX" to "b")::open, target))
        assertEquals("b", File(target, "B.SHX").readText())
    }

    @Test fun unsafeNamesAreRefused() {
        for (bad in listOf("../evil.shx", "a/b.shx", ".hidden.shx", "index.txt")) {
            assertThrows(bad, IOException::class.java) { indexNames("$bad\t1\t0\n") }
        }
        assertEquals(listOf("A.SHX", "B (2).SHX"), indexNames("A.SHX\t1\t0\n\nB (2).SHX\t2\t0\n"))
    }

    /** A build without fonts (`-PshxFonts=none`) removes an earlier build's copy. */
    @Test fun aBuildWithoutFontsRemovesTheOldCopy() {
        install(assets("ROMANS.SHX" to "romans")::open, target)
        assertEquals(Installed.NONE, install(Assets(emptyMap())::open, target))
        assertFalse(target.exists())
        assertEquals(Installed.NONE, install(Assets(emptyMap())::open, target))
    }

    /** A build with fewer fonts (`-PshxFonts=free`) drops the ones left out. */
    @Test fun aSmallerSetDropsTheLeftOutFonts() {
        install(assets("TXT.SHX" to "autodesk", "NASKH.SHX" to "naskh")::open, target)
        assertEquals(Installed.COPIED, install(assets("NASKH.SHX" to "naskh")::open, target))
        assertFalse(File(target, "TXT.SHX").exists())
        assertTrue(File(target, "NASKH.SHX").exists())
    }

    @Test fun anEmptyIndexIsAnError() {
        assertThrows(IOException::class.java) { install(Assets(mapOf("index.txt" to ""))::open, target) }
    }
}
