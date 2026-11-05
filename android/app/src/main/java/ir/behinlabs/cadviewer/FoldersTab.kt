package ir.behinlabs.cadviewer

import android.net.Uri
import android.text.format.DateUtils
import android.text.format.Formatter
import android.util.Log
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** A folder's listing as it loads: [entries] null while reading, [error] set when it cannot be read. */
private data class Listing(val entries: List<FolderEntry>? = null, val error: String? = null)

/** Steps into a folder, kept as one string so they survive a restart: `id NUL name NUL id NUL name…`. */
private const val SEP = '\u0000'

private fun encodeSteps(steps: List<Pair<String, String>>) = steps.joinToString(SEP.toString()) { "${it.first}$SEP${it.second}" }

private fun decodeSteps(text: String): List<Pair<String, String>> =
    if (text.isEmpty()) emptyList() else text.split(SEP).chunked(2).filter { it.size == 2 }.map { it[0] to it[1] }

/**
 * The start screen's project folders: the list of folders, or, inside one,
 * its subfolders and drawings (with a search over this level). Back climbs
 * out a folder at a time.
 */
@Composable
internal fun FoldersTab(state: AppState) {
    var openUri by rememberSaveable { mutableStateOf<String?>(null) }
    var stepsText by rememberSaveable { mutableStateOf("") }
    val folder = state.projectFolders.firstOrNull { it.uri == openUri }
    if (folder == null) {
        // Not open, or removed meanwhile.
        FolderList(state) { openUri = it.uri; stepsText = "" }
        return
    }
    val steps = remember(stepsText) { decodeSteps(stepsText) }
    BackHandler {
        if (steps.isEmpty()) openUri = null else stepsText = encodeSteps(steps.dropLast(1))
    }
    FolderBrowser(
        state,
        folder,
        steps,
        onEnter = { e -> stepsText = encodeSteps(steps + (e.documentId to e.name)) },
        onUp = { if (steps.isEmpty()) openUri = null else stepsText = encodeSteps(steps.dropLast(1)) },
    )
}

/** Every project folder, and a row to add one. */
@Composable
private fun FolderList(state: AppState, onOpen: (ProjectFolder) -> Unit) {
    val colors = MaterialTheme.colorScheme
    LazyColumn(Modifier.fillMaxSize().widthIn(max = 640.dp), contentPadding = PaddingValues(vertical = 8.dp)) {
        if (state.projectFolders.isEmpty()) {
            item {
                Text(
                    stringResource(R.string.no_project_folders),
                    Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 24.dp),
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
            }
        }
        items(state.projectFolders, key = { it.uri }) { f ->
            Row(
                Modifier.fillMaxWidth().clickable { onOpen(f) }.padding(horizontal = 16.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                FolderBadge()
                Spacer(Modifier.size(14.dp))
                Text(
                    f.name,
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.bodyLarge,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                IconButton(onClick = { state.actions.removeProjectFolder(f) }) {
                    Icon(
                        AppIcons.Close,
                        contentDescription = stringResource(R.string.remove_project_folder),
                        Modifier.size(18.dp),
                        tint = colors.onSurfaceVariant,
                    )
                }
            }
        }
        item {
            Box(Modifier.fillMaxWidth().padding(8.dp), contentAlignment = Alignment.Center) {
                TextButton(onClick = { state.actions.addProjectFolder() }) {
                    Icon(AppIcons.Folder, contentDescription = null, Modifier.size(18.dp))
                    Spacer(Modifier.size(8.dp))
                    Text(stringResource(R.string.add_project_folder))
                }
            }
        }
    }
}

/** Inside a folder: the path with Up, a search, then subfolders and drawings. */
@Composable
private fun FolderBrowser(
    state: AppState,
    folder: ProjectFolder,
    steps: List<Pair<String, String>>,
    onEnter: (FolderEntry) -> Unit,
    onUp: () -> Unit,
) {
    val context = LocalContext.current
    val colors = MaterialTheme.colorScheme
    val here = steps.lastOrNull()?.first
    var query by rememberSaveable(folder.uri, here) { mutableStateOf("") }
    var reload by remember { mutableIntStateOf(0) }
    val listing by produceState(Listing(), folder.uri, here, reload) {
        value = Listing()
        value = withContext(Dispatchers.IO) {
            runCatching { FolderReader.children(context, Uri.parse(folder.uri), here) }
                .fold(
                    { Listing(entries = it) },
                    {
                        Log.w("DwgViewer", "${folder.uri}: listing failed", it)
                        Listing(error = it.message ?: it.javaClass.simpleName)
                    },
                )
        }
    }
    val shown = remember(listing.entries, query) { listing.entries?.let { folderListing(it, query) } }

    Column(Modifier.fillMaxSize().widthIn(max = 640.dp)) {
        Row(Modifier.fillMaxWidth().padding(start = 4.dp, end = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = onUp) { Icon(AppIcons.Back, stringResource(R.string.folder_up)) }
            Text(
                pathLabel(folder.name, steps),
                Modifier.weight(1f),
                style = MaterialTheme.typography.titleSmall,
                maxLines = 1,
                overflow = TextOverflow.StartEllipsis,
            )
        }
        SearchField(
            query,
            { query = it },
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
            placeholder = stringResource(R.string.search_folder),
        )
        when {
            listing.error != null -> Column(
                Modifier.fillMaxWidth().padding(32.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    stringResource(R.string.folder_unreadable),
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.error,
                    textAlign = TextAlign.Center,
                )
                Row {
                    TextButton({ reload++ }) { Text(stringResource(R.string.retry)) }
                    TextButton({ state.actions.removeProjectFolder(folder) }) {
                        Text(stringResource(R.string.remove_project_folder))
                    }
                }
            }
            shown == null -> Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) {
                CircularProgressIndicator(Modifier.size(28.dp))
            }
            shown.isEmpty() -> Text(
                stringResource(if (query.isBlank()) R.string.folder_empty else R.string.folder_no_matches),
                Modifier.fillMaxWidth().padding(32.dp),
                style = MaterialTheme.typography.bodyMedium,
                color = colors.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
            else -> LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(vertical = 4.dp)) {
                items(shown, key = { it.documentId }) { e ->
                    if (e.isFolder) {
                        SubfolderRow(e) { onEnter(e) }
                    } else {
                        DrawingRow(state, folder, e)
                    }
                }
            }
        }
    }
}

@Composable
private fun SubfolderRow(entry: FolderEntry, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FolderBadge()
        Spacer(Modifier.size(14.dp))
        Text(
            entry.name,
            Modifier.weight(1f),
            style = MaterialTheme.typography.bodyLarge,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Icon(AppIcons.Chevron, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun DrawingRow(state: AppState, folder: ProjectFolder, entry: FolderEntry) {
    val context = LocalContext.current
    // The URI it is opened by is the one its preview was kept under.
    val uri = remember(folder.uri, entry.documentId) {
        FolderReader.documentUri(Uri.parse(folder.uri), entry.documentId).toString()
    }
    Row(
        Modifier.fillMaxWidth().clickable(enabled = !state.opening) { state.actions.openFolderDrawing(folder, entry) }
            .padding(horizontal = 16.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        DrawingPreview(state, uri)
        Spacer(Modifier.size(14.dp))
        Column(Modifier.weight(1f)) {
            Text(entry.name, style = MaterialTheme.typography.bodyLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val subtitle = recentSubtitle(
                entry.modified.takeIf { it > 0 }?.let {
                    DateUtils.formatDateTime(
                        context, it,
                        DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_TIME or DateUtils.FORMAT_ABBREV_MONTH,
                    )
                },
                entry.size.takeIf { it > 0 }?.let { Formatter.formatShortFileSize(context, it) },
            )
            if (subtitle.isNotEmpty()) {
                Text(
                    subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/** A folder's mark, the size of a drawing's preview so the rows line up. */
@Composable
private fun FolderBadge() {
    Box(
        Modifier.size(64.dp).clip(RoundedCornerShape(8.dp)).background(MaterialTheme.colorScheme.secondaryContainer),
        contentAlignment = Alignment.Center,
    ) {
        Icon(AppIcons.Folder, contentDescription = null, tint = MaterialTheme.colorScheme.onSecondaryContainer)
    }
}
