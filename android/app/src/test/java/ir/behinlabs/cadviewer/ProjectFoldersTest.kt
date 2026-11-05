package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ProjectFoldersTest {
    private fun file(name: String) = FolderEntry(name, "id/$name", isFolder = false)
    private fun dir(name: String) = FolderEntry(name, "id/$name", isFolder = true)

    private val entries = listOf(
        file("site-10.dwg"), dir("Survey 2"), file("notes.txt"), file("site-2.DXF"),
        dir(".thumbnails"), file(".hidden.dwg"), dir("survey 10"), file("site-2.dwg"), file("site.dwg.bak"),
    )

    @Test fun drawingsAreDwgAndDxfInAnyCase() {
        assertTrue(isDrawingName("a.dwg"))
        assertTrue(isDrawingName("A.DXF"))
        assertFalse(isDrawingName("a.dwg.bak"))
        assertFalse(isDrawingName("dwg"))
        assertFalse(isDrawingName("a.pdf"))
    }

    @Test fun listingShowsFoldersThenDrawingsInNaturalOrder() {
        assertEquals(
            listOf("Survey 2", "survey 10", "site-2.dwg", "site-2.DXF", "site-10.dwg"),
            folderListing(entries).map { it.name },
        )
    }

    @Test fun aSearchKeepsMatchingDrawingsOnly() {
        assertEquals(listOf("site-2.dwg", "site-2.DXF"), folderListing(entries, " SITE-2 ").map { it.name })
        assertEquals(emptyList<FolderEntry>(), folderListing(entries, "survey"))
    }

    @Test fun addingKeepsOrderAndReplacesTheSameTree() {
        val a = ProjectFolder("A", "content://t/a")
        val b = ProjectFolder("B", "content://t/b")
        val a2 = ProjectFolder("A renamed", "content://t/a")
        assertEquals(listOf(a, b), withProjectFolder(listOf(a), b))
        assertEquals(listOf(a2, b), withProjectFolder(listOf(a, b), a2))
        assertEquals(listOf(b), withoutProjectFolder(listOf(a, b), a.uri))
    }

    @Test fun foldersRoundTripThroughText() {
        val folders = listOf(ProjectFolder("Job\t12", "content://t/1"), ProjectFolder("Topo", "content://t/2"))
        val back = decodeProjectFolders(encodeProjectFolders(folders))
        assertEquals(listOf("Job 12", "Topo"), back.map { it.name })
        assertEquals(folders.map { it.uri }, back.map { it.uri })
    }

    @Test fun unreadableAndRepeatedLinesAreDropped() {
        val back = decodeProjectFolders("garbage\n\tname\ncontent://x\tA\ncontent://x\tB\ncontent://y\t ")
        assertEquals(listOf(ProjectFolder("A", "content://x"), ProjectFolder("folder", "content://y")), back)
    }

    @Test fun pathLabelJoinsTheSteps() {
        assertEquals("Job", pathLabel("Job", emptyList()))
        assertEquals("Job › CAD › Topo", pathLabel("Job", listOf("1" to "CAD", "2" to "Topo")))
    }
}
