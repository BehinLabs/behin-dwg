import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class FontBundleTest {
    private fun file(name: String, content: String = name, source: String = "src") =
        FontFile(name, "$source:$name") { content.encodeToByteArray() }

    private fun names(b: FontBundle, kind: FontKind) = b.of(kind).map { it.name }

    @Test fun fontsGoToTheirKindsAndOtherFilesAreSkipped() {
        val b = bundleFonts(listOf(listOf(file("txt.shx"), file("BNazanin.ttf"), file("a.OTF"), file("ReadMe.txt"))), emptySet(), emptySet())
        assertEquals(listOf("txt.shx"), names(b, FontKind.SHX))
        assertEquals(listOf("a.OTF", "BNazanin.ttf"), names(b, FontKind.TTF))
    }

    @Test fun anEarlierSourceWinsANameClash() {
        val free = listOf(file("LiberationSans-Regular.ttf", "ours"))
        val archive = listOf(file("liberationsans-regular.TTF", "theirs", "zip"))
        val b = bundleFonts(listOf(free, archive), setOf(1), emptySet())
        assertEquals(listOf("ours"), b.fonts.map { it.bytes.decodeToString() })
        assertEquals(1, b.clashes.size)
    }

    @Test fun sameBytesUnderANameThatNormalisesAlikeIsAnAlias() {
        val b = bundleFonts(listOf(listOf(file("SAS.SHX", "x"), file("SAS_____.SHX", "x"), file("TRAFICB.SHX", "b"), file("TRAFIC_B.SHX", "c"))), emptySet(), emptySet())
        assertEquals(listOf("SAS.SHX", "TRAFIC_B.SHX", "TRAFICB.SHX"), names(b, FontKind.SHX).sortedBy { it.lowercase() })
        assertEquals(1, b.aliases)
    }

    @Test fun theExclusionListAppliesToTheArchiveOnly() {
        val excluded = parseExclusions("# Autodesk\ntxt  # notice\nROMANS.shx\nBNazanin.ttf\nmissing\n")
        assertEquals(setOf("txt", "romans", "bnazanin.ttf", "missing"), excluded)
        val free = listOf(file("txt.shx"))
        val archive = listOf(file("TXT.SHX", "autodesk"), file("romans.shx"), file("BNazanin.ttf"), file("BNazanin.shx"), file("BTitr.ttf"))
        val b = bundleFonts(listOf(free, archive), setOf(1), excluded)
        // The free txt.shx stays; the archive's TXT.SHX is excluded before it clashes.
        assertEquals(listOf("BNazanin.shx", "txt.shx"), names(b, FontKind.SHX).sortedBy { it.lowercase() })
        assertEquals(listOf("BTitr.ttf"), names(b, FontKind.TTF))
        assertEquals(3, b.excluded)
        assertEquals(setOf("missing"), b.unmatched)
    }

    @Test fun indexLinesHoldNameSizeAndCrc() {
        val b = bundleFonts(listOf(listOf(file("a.shx", "abc"))), emptySet(), emptySet())
        assertEquals("a.shx\t3\t891568578", b.fonts.single().indexLine())
    }

    @Test fun unsafeNamesAreRefused() {
        for (bad in listOf(".hidden.ttf", "a\\b.shx", "tab\there.ttf")) {
            assertThrows(bad, IllegalArgumentException::class.java) {
                bundleFonts(listOf(listOf(file(bad))), emptySet(), emptySet())
            }
        }
    }
}
