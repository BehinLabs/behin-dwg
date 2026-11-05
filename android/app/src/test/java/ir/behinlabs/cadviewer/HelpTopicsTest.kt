package ir.behinlabs.cadviewer

import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HelpTopicsTest {
    private fun topic(id: String, title: Int, body: Int, category: HelpCategory = HelpCategory.Basics) =
        HelpTopic(id, category, title, body)

    // title = 1, 3, 5...; body = 2, 4, 6...; the section's name is 100.
    private val texts = mapOf(
        1 to "Distance", 2 to "Tap two points to measure.",
        3 to "Save as", 4 to "Writes the drawing as a distance-free DXF.",
        5 to "Café", 6 to "A place to eat.",
        100 to "Measure",
    )
    private val topics = listOf(
        topic("a", 1, 2, HelpCategory.Measure),
        topic("b", 3, 4),
        topic("c", 5, 6),
    )
    private fun find(q: String, locale: Locale = Locale.ENGLISH) =
        searchHelp(topics, q, locale) { texts[it] ?: "" }.map { it.id }

    @Test fun everyToolHasATopicInItsCategory() {
        for (id in ToolId.entries) {
            val t = helpTopics.single { it.tool == id }
            assertEquals(id.label, t.title)
            assertEquals(id.category.name, t.category.name)
        }
    }

    @Test fun topicIdsAreUniqueAndSectionsAreInOrder() {
        assertEquals(helpTopics.size, helpTopics.map { it.id }.toSet().size)
        assertEquals(helpTopics.map { it.category.ordinal }, helpTopics.map { it.category.ordinal }.sorted())
        assertEquals(HelpCategory.entries.toSet(), helpTopics.map { it.category }.toSet())
    }

    @Test fun aBlankQueryMatchesNothing() {
        assertTrue(find("").isEmpty())
        assertTrue(find("   ").isEmpty())
    }

    @Test fun aTitleMatchRanksAboveATextMatch() {
        // "distance" is the title of a, and only text in b.
        assertEquals(listOf("a", "b"), find("distance"))
    }

    @Test fun everyWordMustMatchInAnyOrderAndInTheSectionName() {
        assertEquals(listOf("a"), find("points tap"))
        assertEquals(listOf("a"), find("measure two"))
        assertTrue(find("points zebra").isEmpty())
    }

    @Test fun caseAndAccentsAreIgnored() {
        assertEquals(listOf("c"), find("CAFE"))
        assertEquals(listOf("c"), find("café"))
    }

    @Test fun turkishCaseFollowsTheLocale() {
        val tr = Locale.forLanguageTag("tr")
        assertEquals("ısı", foldForSearch("ISI", tr))
    }

    @Test fun arabicYehAndKafMatchPersian() {
        assertEquals(foldForSearch("کیلو", Locale.ENGLISH), foldForSearch("كيلو", Locale.ENGLISH))
    }
}
