package ir.behinlabs.cadviewer

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Every language that ships has the whole help, with the same placeholders as the English. */
class HelpResourcesTest {
    private val res = File("src/main/res")
    private val entry = Regex("""<string name="([^"]+)"[^>]*>(.*?)</string>""", RegexOption.DOT_MATCHES_ALL)
    private val placeholder = Regex("""%\d\$[sd]""")

    private fun read(f: File): Map<String, String> =
        entry.findAll(f.readText()).associate { it.groupValues[1] to it.groupValues[2] }

    private val english = read(File(res, "values/help.xml"))

    // Languages that ship a strings.xml also ship the help.
    private val languages = res.listFiles { f -> f.name.startsWith("values-") && File(f, "strings.xml").exists() }
        .orEmpty().filter { it.name != "values-night" }.sortedBy { it.name }

    @Test fun thereAreLanguagesToCheck() {
        assertTrue(english.isNotEmpty())
        assertTrue("found ${languages.size}", languages.size >= 24)
    }

    @Test fun everyLanguageTranslatesEveryHelpString() {
        for (dir in languages) {
            val file = File(dir, "help.xml")
            assertTrue("${dir.name} has no help.xml", file.exists())
            val own = read(file)
            assertEquals("${dir.name}: strings differ", english.keys, own.keys)
            for ((name, text) in own) {
                assertTrue("${dir.name}/$name is empty", text.isNotBlank())
                assertEquals(
                    "${dir.name}/$name: placeholders",
                    placeholder.findAll(english.getValue(name)).map { it.value }.sorted().toList(),
                    placeholder.findAll(text).map { it.value }.sorted().toList(),
                )
                assertTrue("${dir.name}/$name: unescaped apostrophe", Regex("""(?<!\\)'""").find(text) == null)
            }
        }
    }
}
