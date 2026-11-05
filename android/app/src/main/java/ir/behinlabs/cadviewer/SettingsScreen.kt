@file:OptIn(ExperimentalMaterial3Api::class)

package ir.behinlabs.cadviewer

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp

/**
 * Settings: appearance (light/dark, colours), language, drawing. It is a page
 * of its own over the viewer (see [ViewerApp] for how it comes and goes).
 */
@Composable
fun SettingsScreen(state: AppState, onBack: () -> Unit, onAbout: () -> Unit) {
    val settings = state.settings
    val actions = state.actions
    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    Scaffold(
        modifier = Modifier.fillMaxSize().nestedScroll(scroll.nestedScrollConnection),
        containerColor = MaterialTheme.colorScheme.surface,
        topBar = {
            LargeTopAppBar(
                title = { Text(stringResource(R.string.settings)) },
                navigationIcon = {
                    IconButton(onClick = onBack) { Icon(AppIcons.Back, stringResource(R.string.back)) }
                },
                expandedHeight = 104.dp,
                scrollBehavior = scroll,
                colors = TopAppBarDefaults.largeTopAppBarColors(
                    containerColor = MaterialTheme.colorScheme.surface,
                    scrolledContainerColor = MaterialTheme.colorScheme.surface,
                ),
            )
        },
    ) { padding ->
        Column(
            Modifier
                .padding(padding)
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding(),
        ) {
            SettingsHeader(stringResource(R.string.appearance), first = true)
            SettingsCard {
                ThemeModeRow(settings.themeMode) { actions.updateSettings(settings.copy(themeMode = it)) }
            }
            SettingsHeader(stringResource(R.string.colors))
            SettingsCard {
                ColorSettings(settings) { actions.updateSettings(it) }
            }
            if (inAppLanguagePicker) {
                SettingsHeader(stringResource(R.string.language))
                SettingsCard { LanguageRow(state) }
            }
            SettingsHeader(stringResource(R.string.coordinates))
            SettingsCard {
                CoordinateSettings(settings.coordinates) { actions.updateSettings(settings.copy(coordinates = it)) }
            }
            SettingsHeader(stringResource(R.string.rendering))
            SettingsCard {
                SwitchRow(
                    AppIcons.Gpu, stringResource(R.string.gpu_drawing), stringResource(R.string.gpu_hint),
                    state.gpu,
                ) { actions.updateSettings(settings.copy(gpu = it)) }
            }
            SettingsHeader(stringResource(R.string.about))
            SettingsCard {
                SettingsRow(
                    AppIcons.Info, stringResource(R.string.app_name), "${stringResource(R.string.version)} ${state.appVersion}",
                    onClick = onAbout,
                    trailing = { Icon(AppIcons.Chevron, null, tint = MaterialTheme.colorScheme.onSurfaceVariant) },
                )
            }
            Spacer(Modifier.height(32.dp))
        }
    }
}

/** System / Light / Dark as one segmented control. */
@Composable
private fun ThemeModeRow(mode: ThemeMode, onChange: (ThemeMode) -> Unit) {
    val labels = mapOf(
        ThemeMode.System to R.string.theme_system,
        ThemeMode.Light to R.string.theme_light,
        ThemeMode.Dark to R.string.theme_dark,
    )
    val modes = ThemeMode.entries
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp)) {
        modes.forEachIndexed { i, m ->
            SegmentedButton(
                selected = m == mode,
                onClick = { onChange(m) },
                shape = SegmentedButtonDefaults.itemShape(i, modes.size),
            ) {
                Text(stringResource(labels.getValue(m)))
            }
        }
    }
}

/** The app's language: the row shows the current one, a tap opens the list. */
@Composable
private fun LanguageRow(state: AppState) {
    var open by remember { mutableStateOf(false) }
    val current = state.languages.firstOrNull { it.tag == state.languageTag }?.name
        ?: stringResource(R.string.language_system)
    SettingsRow(
        AppIcons.Language, stringResource(R.string.language), current,
        onClick = { open = true },
        trailing = { Icon(AppIcons.Chevron, null, tint = MaterialTheme.colorScheme.onSurfaceVariant) },
    )
    if (open) {
        val pick = { tag: String? -> open = false; state.actions.chooseLanguage(tag) }
        AlertDialog(
            onDismissRequest = { open = false },
            title = { Text(stringResource(R.string.language)) },
            text = {
                LazyColumn {
                    item {
                        LanguageChoice(stringResource(R.string.language_system), state.languageTag == null) { pick(null) }
                    }
                    items(state.languages, key = { it.tag }) { l ->
                        LanguageChoice(l.name, l.tag == state.languageTag) { pick(l.tag) }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { open = false }) { Text(stringResource(R.string.done)) }
            },
        )
    }
}

@Composable
private fun LanguageChoice(name: String, selected: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected = selected, onClick = null, modifier = Modifier.padding(end = 16.dp, start = 4.dp).size(24.dp))
        Text(name, style = MaterialTheme.typography.bodyLarge)
    }
}
