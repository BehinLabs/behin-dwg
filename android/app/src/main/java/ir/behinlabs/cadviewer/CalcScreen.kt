@file:OptIn(ExperimentalMaterial3Api::class)

package ir.behinlabs.cadviewer

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import java.util.Locale
import uniffi.dwg_android.Transformed
import uniffi.dwg_android.crsGeographic
import uniffi.dwg_android.resolveCrs
import uniffi.dwg_android.transformPoint

/** A coordinate value as a field takes it (a dot decimal, US style). */
private fun fmt(v: Double, geo: Boolean = false): String =
    String.format(Locale.US, if (geo) "%.8f" else "%.6f", v)

/**
 * A coordinate conversion on its own page (no drawing needed): a point from
 * one coordinate system to another, easting / northing or longitude /
 * latitude — the same systems the survey tools place drawings with.
 */
@Composable
fun CalcScreen(state: AppState, onBack: () -> Unit) {
    var from by rememberSaveable { mutableStateOf("EPSG:4326") }
    var to by rememberSaveable { mutableStateOf("UTM84-39N") }
    var x by rememberSaveable { mutableStateOf("") }
    var y by rememberSaveable { mutableStateOf("") }
    var result by remember { mutableStateOf<Transformed?>(null) }
    var invalid by remember { mutableStateOf(false) }
    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()

    val fromCrs = remember(from) { runCatching { resolveCrs(from.trim()) }.getOrNull() }
    val toCrs = remember(to) { runCatching { resolveCrs(to.trim()) }.getOrNull() }
    val fromGeo = remember(fromCrs) { fromCrs?.let { crsGeographic(it) } == true }
    val toGeo = remember(toCrs) { toCrs?.let { crsGeographic(it) } == true }

    LaunchedEffect(fromCrs, toCrs, x, y) {
        result = null
        invalid = false
        val fx = x.replace(',', '.').trim().toDoubleOrNull() ?: return@LaunchedEffect
        val fy = y.replace(',', '.').trim().toDoubleOrNull() ?: return@LaunchedEffect
        val a = fromCrs ?: return@LaunchedEffect
        val b = toCrs ?: return@LaunchedEffect
        result = transformPoint(a, b, fx, fy)
        invalid = result == null
    }

    Scaffold(
        modifier = Modifier.fillMaxSize().nestedScroll(scroll.nestedScrollConnection),
        containerColor = MaterialTheme.colorScheme.surface,
        topBar = {
            LargeTopAppBar(
                title = { Text(stringResource(R.string.calc_title)) },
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
                .padding(horizontal = 16.dp)
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding(),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            CrsField(stringResource(R.string.calc_from), from, fromCrs, state) { from = it }
            RecentCrsChips(state.recentCrs, from.takeIf { fromCrs != null }) { from = it }
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OutlinedTextField(
                    x, { x = it },
                    label = { Text(stringResource(if (fromGeo) R.string.calc_longitude else R.string.calc_easting)) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text, imeAction = ImeAction.Next),
                    modifier = Modifier.weight(1f),
                )
                OutlinedTextField(
                    y, { y = it },
                    label = { Text(stringResource(if (fromGeo) R.string.calc_latitude else R.string.calc_northing)) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                    modifier = Modifier.weight(1f),
                )
            }
            OutlinedButton(onClick = {
                val f = from
                from = to
                to = f
                val r = result
                if (r != null) {
                    x = fmt(r.x, geo = toGeo)
                    y = fmt(r.y, geo = toGeo)
                }
            }) { Text(stringResource(R.string.calc_swap)) }
            CrsField(stringResource(R.string.calc_to), to, toCrs, state) { to = it }
            RecentCrsChips(state.recentCrs, to.takeIf { toCrs != null }) { to = it }

            when {
                invalid -> Text(
                    stringResource(R.string.calc_invalid),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.error,
                )
                result != null -> {
                    val r = result!!
                    val display = state.settings.coordinates
                    val northFirst = !toGeo && display.order == AxisOrder.NorthEast
                    val text = when {
                        toGeo -> formatLatLon(r.x, r.y, display)
                        northFirst -> ltr("${fmt(r.y)}, ${fmt(r.x)}")
                        else -> ltr("${fmt(r.x)}, ${fmt(r.y)}")
                    }
                    val clipboard = LocalClipboardManager.current
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(text, style = MaterialTheme.typography.titleLarge)
                        val firstLabel = stringResource(if (toGeo) R.string.calc_longitude else if (northFirst) R.string.calc_northing else R.string.calc_easting)
                        val secondLabel = stringResource(if (toGeo) R.string.calc_latitude else if (northFirst) R.string.calc_easting else R.string.calc_northing)
                        val firstVal = if (northFirst) fmt(r.y) else fmt(r.x, geo = toGeo)
                        val secondVal = if (northFirst) fmt(r.x) else fmt(r.y, geo = toGeo)
                        Text(
                            "$firstLabel $firstVal  ·  $secondLabel $secondVal",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Button(onClick = { clipboard.setText(AnnotatedString(text)) }) {
                            Text(stringResource(R.string.calc_copy))
                        }
                    }
                }
            }
        }
    }
}

/** A coordinate system field: its resolved definition under it, or the "unknown" hint. */
@Composable
private fun CrsField(label: String, value: String, resolved: String?, state: AppState, onChange: (String) -> Unit) {
    OutlinedTextField(
        value, onChange,
        label = { Text(label) },
        supportingText = {
            Text(
                when {
                    value.isBlank() -> ""
                    resolved != null -> ltr(resolved)
                    else -> stringResource(R.string.geo_crs_unknown)
                },
            )
        },
        isError = resolved == null && value.isNotBlank(),
        singleLine = true,
        modifier = Modifier.fillMaxWidth(),
    )
}
