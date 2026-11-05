@file:OptIn(ExperimentalMaterial3Api::class)

package ir.behinlabs.cadviewer

import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

private val HelpCategory.icon: ImageVector
    get() = when (this) {
        HelpCategory.Basics -> AppIcons.Help
        HelpCategory.Measure -> ToolCategory.Measure.icon
        HelpCategory.Survey -> ToolCategory.Survey.icon
        HelpCategory.View -> ToolCategory.View.icon
        HelpCategory.Select -> ToolCategory.Select.icon
        HelpCategory.File -> ToolCategory.File.icon
        HelpCategory.Settings -> AppIcons.Settings
    }

/** What a [LazyColumn] row of the page is; the keys keep scroll and expansion steady while filtering. */
private sealed interface HelpRow {
    val key: String

    data class Header(val category: HelpCategory) : HelpRow {
        override val key get() = "h_${category.name}"
    }

    data class Entry(val topic: HelpTopic) : HelpRow {
        override val key get() = "t_${topic.id}"
    }

    data object Empty : HelpRow {
        override val key get() = "empty"
    }
}

/**
 * Help: every tool and setting explained, by category, with a search. The
 * text is in string resources, so it is in the app's language; the search
 * reads the same text. A page of its own like [SettingsScreen].
 */
@Composable
fun HelpScreen(onBack: () -> Unit) {
    val context = LocalContext.current
    val locale = LocalConfiguration.current.locales[0]
    var query by rememberSaveable { mutableStateOf("") }
    // "" is All; else a HelpCategory name. Open topics are kept as their ids joined by a space.
    var filter by rememberSaveable { mutableStateOf("") }
    var openIds by rememberSaveable { mutableStateOf("") }
    val searching = query.isNotBlank()

    val rows = remember(query, filter, locale) {
        val inFilter = helpTopics.filter { filter.isEmpty() || it.category.name == filter }
        if (searching) {
            val hits = searchHelp(inFilter, query, locale) { context.getString(it) }
            if (hits.isEmpty()) listOf(HelpRow.Empty) else hits.map { HelpRow.Entry(it) }
        } else {
            inFilter.groupBy { it.category }.flatMap { (cat, topics) ->
                listOf<HelpRow>(HelpRow.Header(cat)) + topics.map { HelpRow.Entry(it) }
            }
        }
    }

    Scaffold(
        modifier = Modifier.fillMaxSize(),
        containerColor = MaterialTheme.colorScheme.surface,
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.help)) },
                navigationIcon = {
                    IconButton(onClick = onBack) { Icon(AppIcons.Back, stringResource(R.string.back)) }
                },
                colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.surface),
            )
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            SearchField(
                query, { query = it },
                Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                placeholder = stringResource(R.string.help_search),
            )
            CategoryChips(filter) { filter = it }
            LazyColumn(
                Modifier.fillMaxSize().navigationBarsPadding(),
                contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 32.dp),
            ) {
                items(rows, key = { it.key }) { row ->
                    when (row) {
                        is HelpRow.Header -> SettingsHeader(stringResource(row.category.label))
                        is HelpRow.Entry -> {
                            val id = row.topic.id
                            val expanded = searching || id in openIds.split(' ')
                            TopicCard(row.topic, expanded, showCategory = searching) {
                                val ids = openIds.split(' ').filter { it.isNotEmpty() }
                                openIds = (if (id in ids) ids - id else ids + id).joinToString(" ")
                            }
                        }
                        HelpRow.Empty -> Text(
                            stringResource(R.string.help_no_results, query.trim()),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 28.dp, vertical = 24.dp),
                        )
                    }
                }
            }
        }
    }
}

/** All, then one chip per section. */
@Composable
private fun CategoryChips(selected: String, onPick: (String) -> Unit) {
    LazyRow(
        Modifier.fillMaxWidth(),
        contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item { FilterChip(selected.isEmpty(), { onPick("") }, { Text(stringResource(R.string.help_all)) }) }
        items(HelpCategory.entries, key = { it.name }) { c ->
            FilterChip(
                selected == c.name,
                { onPick(if (selected == c.name) "" else c.name) },
                { Text(stringResource(c.label)) },
                leadingIcon = { Icon(c.icon, null, Modifier.size(18.dp)) },
            )
        }
    }
}

/** A topic: its icon and title, and the explanation once opened. */
@Composable
private fun TopicCard(topic: HelpTopic, expanded: Boolean, showCategory: Boolean, onToggle: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Surface(
        shape = RoundedCornerShape(20.dp),
        color = colors.surfaceContainer,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 3.dp),
    ) {
        Column(
            Modifier
                .clickable(onClick = onToggle)
                .semantics { role = Role.Button }
                .animateContentSize()
                .padding(horizontal = 16.dp, vertical = 12.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                Box(
                    Modifier.size(40.dp).clip(CircleShape).background(colors.secondaryContainer),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        topic.tool?.icon ?: topic.category.icon, null,
                        Modifier.size(22.dp), tint = colors.onSecondaryContainer,
                    )
                }
                Column(Modifier.weight(1f)) {
                    Text(stringResource(topic.title), style = MaterialTheme.typography.bodyLarge)
                    if (showCategory) {
                        Text(
                            stringResource(topic.category.label),
                            style = MaterialTheme.typography.labelSmall,
                            color = colors.primary,
                        )
                    }
                }
                Icon(
                    AppIcons.Chevron, null,
                    Modifier.rotate(if (expanded) 90f else 0f),
                    tint = colors.onSurfaceVariant,
                )
            }
            if (expanded) {
                Text(
                    stringResource(topic.body),
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.onSurfaceVariant,
                    modifier = Modifier.padding(top = 10.dp, start = 56.dp),
                )
            }
        }
    }
}
