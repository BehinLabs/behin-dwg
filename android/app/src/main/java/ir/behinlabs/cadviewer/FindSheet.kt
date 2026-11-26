@file:OptIn(ExperimentalMaterial3Api::class)

package ir.behinlabs.cadviewer

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.dwg_android.TextInfo

/** The key of a hit row: lazy list keys must fit a Bundle, and a `ULong` does not. */
internal fun TextInfo.listKey(): String = "$handle-${text.hashCode()}"

/** The drawing's texts: search what they say, a tap selects and zooms there. */
@Composable
fun FindSheet(state: AppState) {
    var query by rememberSaveable { mutableStateOf("") }
    var hits by remember { mutableStateOf<List<TextInfo>>(emptyList()) }
    LaunchedEffect(query) {
        val q = query
        if (q.isBlank()) hits = emptyList() else state.actions.searchTexts(q) { if (query == q) hits = it }
    }
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        Column(Modifier.padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(stringResource(R.string.tool_search), style = MaterialTheme.typography.headlineSmall)
            SearchField(query, { query = it }, placeholder = stringResource(R.string.find_hint))
            if (query.isNotBlank()) {
                if (hits.isEmpty()) {
                    Text(stringResource(R.string.find_none), color = MaterialTheme.colorScheme.onSurfaceVariant)
                } else {
                    LazyColumn(Modifier.heightIn(max = 280.dp)) {
                        items(hits, key = { it.listKey() }) { t ->
                            Column(
                                Modifier.fillMaxWidth().clickable { state.actions.goToPoint(t.handle) }.padding(vertical = 8.dp),
                            ) {
                                Text(
                                    ltr(t.text),
                                    style = MaterialTheme.typography.bodyLarge,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                if (t.layer.isNotEmpty()) {
                                    Text(
                                        t.layer,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
        Spacer(Modifier.height(24.dp))
    }
}
