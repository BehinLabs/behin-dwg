package ir.behinlabs.cadviewer

import android.text.format.DateUtils
import android.text.format.Formatter
import android.graphics.BitmapFactory
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.slideInVertically
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.TabRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Which list the start screen shows. */
private enum class RecentTab { Recent, Favorites, Folders }

/**
 * The start screen. With nothing opened yet: the app, what to open and how to
 * move about. Once there are recent drawings or project folders: the same,
 * compact, over three tabs (all recent, the starred, the project folders).
 */
@Composable
internal fun WelcomeScreen(state: AppState) {
    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        var shown by remember { mutableStateOf(false) }
        LaunchedEffect(Unit) { shown = true }
        AnimatedVisibility(
            visible = shown,
            enter = fadeIn(tween(500)) + slideInVertically(tween(500)) { it / 6 },
        ) {
            if (state.recentFiles.isEmpty() && state.projectFolders.isEmpty()) {
                FullWelcome({ state.actions.open() }, { state.actions.addProjectFolder() })
            } else {
                Column(
                    Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().padding(top = 64.dp),
                ) {
                    CompactWelcome { state.actions.open() }
                    RecentTabs(state)
                }
            }
        }
    }
}

/** The welcome with nothing to list: the app, its use and the button. */
@Composable
private fun FullWelcome(onOpen: () -> Unit, onAddFolder: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Column(
        Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Box(
            Modifier.size(112.dp).clip(CircleShape).background(colors.primaryContainer),
            contentAlignment = Alignment.Center,
        ) {
            Icon(AppIcons.Open, contentDescription = null, Modifier.size(48.dp), tint = colors.onPrimaryContainer)
        }
        Spacer(Modifier.height(28.dp))
        Text(
            stringResource(R.string.app_name),
            style = MaterialTheme.typography.headlineMedium,
            fontWeight = FontWeight.SemiBold,
        )
        Spacer(Modifier.height(10.dp))
        Text(
            stringResource(R.string.welcome_body),
            style = MaterialTheme.typography.bodyMedium,
            color = colors.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(32.dp))
        Button(onClick = onOpen) {
            Icon(AppIcons.Open, contentDescription = null, Modifier.size(18.dp))
            Spacer(Modifier.size(8.dp))
            Text(stringResource(R.string.choose_drawing))
        }
        Spacer(Modifier.height(8.dp))
        TextButton(onClick = onAddFolder) {
            Icon(AppIcons.Folder, contentDescription = null, Modifier.size(18.dp))
            Spacer(Modifier.size(8.dp))
            Text(stringResource(R.string.add_project_folder))
        }
    }
}

/** The welcome as one row: a small mark, the name with a line of help, and a small button. */
@Composable
private fun CompactWelcome(onOpen: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(44.dp).clip(CircleShape).background(colors.primaryContainer),
            contentAlignment = Alignment.Center,
        ) {
            Icon(AppIcons.Open, contentDescription = null, Modifier.size(22.dp), tint = colors.onPrimaryContainer)
        }
        Spacer(Modifier.size(12.dp))
        Column(Modifier.weight(1f)) {
            Text(
                stringResource(R.string.app_name),
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                stringResource(R.string.welcome_short),
                style = MaterialTheme.typography.bodySmall,
                color = colors.onSurfaceVariant,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Spacer(Modifier.size(8.dp))
        FilledTonalButton(onClick = onOpen) {
            Icon(AppIcons.Open, contentDescription = null, Modifier.size(18.dp))
            Spacer(Modifier.size(6.dp))
            Text(stringResource(R.string.open))
        }
    }
}

/** The "Recent", "Favorites" and "Folders" tabs over their list. */
@Composable
private fun RecentTabs(state: AppState) {
    // With folders but nothing opened yet, the folders are what there is to see.
    var tab by rememberSaveable {
        mutableStateOf(if (state.recentFiles.isEmpty()) RecentTab.Folders else RecentTab.Recent)
    }
    val recent = remember(state.recentFiles) { recentOf(state.recentFiles) }
    val favorites = remember(state.recentFiles) { favoritesOf(state.recentFiles) }
    TabRow(selectedTabIndex = tab.ordinal, containerColor = MaterialTheme.colorScheme.background) {
        Tab(
            selected = tab == RecentTab.Recent,
            onClick = { tab = RecentTab.Recent },
            text = { Text(stringResource(R.string.recent_files)) },
        )
        Tab(
            selected = tab == RecentTab.Favorites,
            onClick = { tab = RecentTab.Favorites },
            text = { Text(stringResource(R.string.favorite_files)) },
        )
        Tab(
            selected = tab == RecentTab.Folders,
            onClick = { tab = RecentTab.Folders },
            text = { Text(stringResource(R.string.project_folders)) },
        )
    }
    if (tab == RecentTab.Folders) {
        FoldersTab(state)
        return
    }
    val files = if (tab == RecentTab.Recent) recent else favorites
    if (files.isEmpty()) {
        Text(
            stringResource(if (tab == RecentTab.Recent) R.string.no_recent else R.string.no_favorites),
            Modifier.fillMaxWidth().padding(32.dp),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        return
    }
    LazyColumn(Modifier.fillMaxSize().widthIn(max = 640.dp), contentPadding = androidx.compose.foundation.layout.PaddingValues(vertical = 8.dp)) {
        items(files, key = { it.uri }) { file -> RecentRow(state, file, forgettable = tab == RecentTab.Recent) }
    }
}

/**
 * One drawing: its preview, name, when it was opened and its size; the star,
 * and under Recent the cross that takes it off Recent (a favorite keeps its star).
 */
@Composable
private fun RecentRow(state: AppState, file: RecentFile, forgettable: Boolean) {
    val colors = MaterialTheme.colorScheme
    val context = LocalContext.current
    Row(
        Modifier.fillMaxWidth().clickable(enabled = !state.opening) { state.actions.openRecent(file) }.padding(horizontal = 16.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        DrawingPreview(state, file.uri)
        Spacer(Modifier.size(14.dp))
        Column(Modifier.weight(1f)) {
            Text(
                file.name,
                style = MaterialTheme.typography.bodyLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val subtitle = recentSubtitle(
                file.openedAt.takeIf { it > 0 }?.let { opened ->
                    DateUtils.formatDateTime(
                        context, opened,
                        DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_TIME or DateUtils.FORMAT_ABBREV_MONTH,
                    )
                },
                file.size.takeIf { it > 0 }?.let { Formatter.formatShortFileSize(context, it) },
            )
            if (subtitle.isNotEmpty()) {
                Text(
                    subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        IconButton(onClick = { state.actions.toggleFavorite(file) }) {
            Icon(
                if (file.favorite) AppIcons.Star else AppIcons.StarOutline,
                contentDescription = stringResource(if (file.favorite) R.string.recent_unstar else R.string.recent_star),
                tint = if (file.favorite) colors.primary else colors.onSurfaceVariant,
            )
        }
        if (forgettable) {
            IconButton(onClick = { state.actions.forgetRecent(file) }) {
                Icon(
                    AppIcons.Close,
                    contentDescription = stringResource(R.string.recent_forget),
                    Modifier.size(18.dp),
                    tint = colors.onSurfaceVariant,
                )
            }
        }
    }
}

/** The drawing at [uri]'s picture (a placeholder until it is drawn, or when it cannot be). */
@Composable
internal fun DrawingPreview(state: AppState, uri: String) {
    val context = LocalContext.current
    val picture by produceState<ImageBitmap?>(null, uri, state.thumbnailRevision) {
        value = withContext(Dispatchers.IO) {
            runCatching {
                thumbnailFile(context, uri).takeIf { it.exists() }?.let { BitmapFactory.decodeFile(it.path)?.asImageBitmap() }
            }.getOrNull()
        }
    }
    Box(
        Modifier.size(64.dp).clip(RoundedCornerShape(8.dp)).background(MaterialTheme.colorScheme.surfaceVariant),
        contentAlignment = Alignment.Center,
    ) {
        picture?.let {
            Image(it, contentDescription = null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
        } ?: Icon(AppIcons.Description, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** "Nov 5, 9:46 PM · 1.2 MB", whichever of the two is known. */
internal fun recentSubtitle(opened: String?, size: String?): String =
    listOfNotNull(opened, size).joinToString(" · ")
