package ir.behinlabs.cadviewer

import androidx.annotation.StringRes
import java.text.Normalizer
import java.util.Locale

/** The help page's sections, in order: the tool bar's categories between the basics and the settings. */
enum class HelpCategory(@StringRes val label: Int) {
    Basics(R.string.help_cat_basics),
    Measure(R.string.tools_measure),
    Survey(R.string.tools_survey),
    View(R.string.tools_view),
    Select(R.string.tools_select),
    File(R.string.tools_file),
    Settings(R.string.help_cat_settings),
}

/**
 * One help entry. [id] is stable (it is what the page remembers as open);
 * [title] and [body] are string resources, so the page is in the app's
 * language. A tool's topic takes the tool's own label as its title.
 */
data class HelpTopic(
    val id: String,
    val category: HelpCategory,
    @StringRes val title: Int,
    @StringRes val body: Int,
    val tool: ToolId? = null,
)

private fun ToolCategory.helpCategory() = when (this) {
    ToolCategory.Measure -> HelpCategory.Measure
    ToolCategory.Survey -> HelpCategory.Survey
    ToolCategory.View -> HelpCategory.View
    ToolCategory.Select -> HelpCategory.Select
    ToolCategory.File -> HelpCategory.File
}

@get:StringRes
private val ToolId.helpBody: Int
    get() = when (this) {
        ToolId.Distance -> R.string.help_tool_distance
        ToolId.Area -> R.string.help_tool_area
        ToolId.Angle -> R.string.help_tool_angle
        ToolId.IdPoint -> R.string.help_tool_id_point
        ToolId.Snaps -> R.string.help_tool_snaps
        ToolId.CoordinateSystem -> R.string.help_tool_coordinate_system
        ToolId.Position -> R.string.help_tool_position
        ToolId.Follow -> R.string.help_tool_follow
        ToolId.HeadingUp -> R.string.help_tool_heading_up
        ToolId.Stakeout -> R.string.help_tool_stakeout
        ToolId.RecordPoint -> R.string.help_tool_record_point
        ToolId.Points -> R.string.help_tool_points
        ToolId.Basemap -> R.string.help_tool_basemap
        ToolId.Layers -> R.string.help_tool_layers
        ToolId.Layouts -> R.string.help_tool_layouts
        ToolId.Section -> R.string.help_tool_section
        ToolId.Wireframe -> R.string.help_tool_wireframe
        ToolId.Deselect -> R.string.help_tool_deselect
        ToolId.SelectionInfo -> R.string.help_tool_details
        ToolId.Search -> R.string.help_tool_search
        ToolId.Isolate -> R.string.help_tool_isolate
        ToolId.Hide -> R.string.help_tool_hide
        ToolId.ShowAll -> R.string.help_tool_show_all
        ToolId.OpenFile -> R.string.help_tool_open_file
        ToolId.CloseFile -> R.string.help_tool_close_file
        ToolId.DrawingInfo -> R.string.help_tool_drawing_info
        ToolId.SaveAs -> R.string.help_tool_save_as
    }

private fun general(id: String, category: HelpCategory, @StringRes title: Int, @StringRes body: Int) =
    HelpTopic(id, category, title, body)

private fun tool(id: ToolId) = HelpTopic("tool_${id.name}", id.category.helpCategory(), id.label, id.helpBody, id)

/**
 * Every topic, in the order the page lists them: a tool's topic sits in its
 * tool bar category, in the bar's order. A new [ToolId] needs a body in
 * [helpBody] (the compiler asks) and a string in every language
 * ([HelpResourcesTest] checks).
 */
val helpTopics: List<HelpTopic> = buildList {
    add(general("open", HelpCategory.Basics, R.string.help_open_title, R.string.help_open_body))
    add(general("navigate", HelpCategory.Basics, R.string.help_navigate_title, R.string.help_navigate_body))
    add(general("history", HelpCategory.Basics, R.string.help_history_title, R.string.help_history_body))
    add(general("toolbar", HelpCategory.Basics, R.string.help_toolbar_title, R.string.help_toolbar_body))
    add(general("3d", HelpCategory.Basics, R.string.help_3d_title, R.string.help_3d_body))
    add(general("select", HelpCategory.Select, R.string.help_select_title, R.string.help_select_body))
    ToolId.entries.forEach { add(tool(it)) }
    add(general("appearance", HelpCategory.Settings, R.string.help_appearance_title, R.string.help_appearance_body))
    add(general("language", HelpCategory.Settings, R.string.help_language_title, R.string.help_language_body))
    add(general("coordinates", HelpCategory.Settings, R.string.help_coordinates_title, R.string.help_coordinates_body))
    add(general("rendering", HelpCategory.Settings, R.string.help_rendering_title, R.string.help_rendering_body))
}.sortedBy { it.category.ordinal } // stable: keeps the order above within a category

private val MARKS = Regex("\\p{M}+")

/**
 * Text as compared by the search: lower case in [locale], without accents or
 * vowel marks, and with the Arabic forms of yeh and kaf folded onto the
 * Persian ones (a keyboard types either).
 */
fun foldForSearch(text: String, locale: Locale): String =
    Normalizer.normalize(text.lowercase(locale), Normalizer.Form.NFD)
        .replace(MARKS, "")
        .replace('ي', 'ی')
        .replace('ك', 'ک')

/**
 * The topics that match [query], best first. Every word of the query has to
 * occur in the topic's title, section name or text (in any order, parts of
 * words count); a word in the title ranks above one only in the text. A blank
 * query matches nothing here: the page lists everything then. [text] reads a
 * string resource in the app's language.
 */
fun searchHelp(
    topics: List<HelpTopic>,
    query: String,
    locale: Locale,
    text: (Int) -> String,
): List<HelpTopic> {
    val words = foldForSearch(query, locale).split(Regex("\\s+")).filter { it.isNotEmpty() }
    if (words.isEmpty()) return emptyList()
    return topics.mapNotNull { topic ->
        val title = foldForSearch(text(topic.title), locale)
        val rest = foldForSearch("${text(topic.category.label)} ${text(topic.body)}", locale)
        if (words.any { it !in title && it !in rest }) null
        else topic to words.count { it in title }
    }
        .sortedByDescending { it.second } // stable: ties keep the page's order
        .map { it.first }
}
