@file:OptIn(ExperimentalMaterial3Api::class)

package ir.behinlabs.cadviewer

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.sin

/** The position's colour (a map's blue), the stakeout target's, recorded points', imported points' and the track's. */
private val PositionBlue = Color(0xFF1E88E5)
private val StakeAccent = Color(0xFFE91E63)
private val RecordedColor = Color(0xFF43A047)
private val ImportedColor = Color(0xFFF57C00)
private val TrackColor = Color(0xFF00897B)

/** Whether the view is a plan (from the top), where positions are drawn. */
private fun Viewer.isPlan() = abs(angle().elevation - 90.0) < 1e-6

/** A pixel of the screen showing drawing point (`x`, `y`). */
private fun Viewer.pixelOf(screen: Screen, x: Double, y: Double): Offset? =
    viewPointOf(x, y)?.let { (vx, vy) -> screen.toPixel(vx, vy).let { (px, py) -> Offset(px.toFloat(), py.toFloat()) } }

/**
 * The device's position (a dot in its accuracy circle, a cone the way it
 * faces), the stakeout target with a line to it, and the recorded points.
 * Drawn each frame so it follows a pan or a zoom; on a plan of the model only.
 */
@Composable
fun PositionOverlay(state: AppState) {
    val p = state.position
    val target = state.stakeout?.target
    val recorded = state.recorded
    val imported = state.imported
    val track = state.track.points
    if (!state.hasDrawing || state.unloading || state.layout != 0u) return
    if (!p.on && target == null && recorded.isEmpty() && imported.isEmpty() && track.isEmpty()) return
    val text = rememberTextMeasurer()
    var tick by remember { mutableLongStateOf(0L) }
    LaunchedEffect(Unit) {
        while (true) withFrameNanos { tick = it }
    }
    Canvas(Modifier.fillMaxSize()) {
        tick.let { }
        val v = state.viewer ?: return@Canvas
        if (!v.isPlan()) return@Canvas
        val screen = v.screen() ?: return@Canvas
        val w = 2.dp.toPx()
        // Recorded points: a small cross and the number (labels only while they stay readable).
        val labelled = recorded.size <= MAX_LABELS
        for (r in recorded) {
            val o = v.pixelOf(screen, r.point.x, r.point.y) ?: continue
            if (o.x < -50 || o.y < -50 || o.x > size.width + 50 || o.y > size.height + 50) continue
            val s = 5.dp.toPx()
            drawLine(RecordedColor, Offset(o.x - s, o.y - s), Offset(o.x + s, o.y + s), w)
            drawLine(RecordedColor, Offset(o.x - s, o.y + s), Offset(o.x + s, o.y - s), w)
            if (labelled) {
                drawText(text, r.number, Offset(o.x + s + 2.dp.toPx(), o.y - 16.dp.toPx()), TextStyle(color = RecordedColor, fontSize = 12.sp))
            }
        }
        // Imported points: an orange cross and its number or code.
        val labelledImported = imported.size <= MAX_LABELS
        for (r in imported) {
            val o = v.pixelOf(screen, r.x, r.y) ?: continue
            if (o.x < -50 || o.y < -50 || o.x > size.width + 50 || o.y > size.height + 50) continue
            val s = 5.dp.toPx()
            drawLine(ImportedColor, Offset(o.x - s, o.y - s), Offset(o.x + s, o.y + s), w)
            drawLine(ImportedColor, Offset(o.x - s, o.y + s), Offset(o.x + s, o.y - s), w)
            if (labelledImported) {
                val label = r.number.ifEmpty { r.code }
                if (label.isNotEmpty()) {
                    drawText(text, label, Offset(o.x + s + 2.dp.toPx(), o.y + 4.dp.toPx()), TextStyle(color = ImportedColor, fontSize = 12.sp))
                }
            }
        }
        // The recorded track: a line through the fixes that sit on the drawing
        // (an unplaced stretch leaves a gap rather than jumping across).
        if (track.size >= 2) {
            val path = Path()
            var started = false
            for (q in track) {
                val o = if (q.x != null && q.y != null) v.pixelOf(screen, q.x!!, q.y!!) else null
                if (o == null) {
                    started = false
                    continue
                }
                if (started) path.lineTo(o.x, o.y) else path.moveTo(o.x, o.y)
                started = true
            }
            if (started) drawPath(path, TrackColor.copy(alpha = 0.9f), style = Stroke(2.dp.toPx()))
        }
        val here = p.here
        val at = here?.let { v.pixelOf(screen, it.point.x, it.point.y) }
        val goal = target?.let { v.pixelOf(screen, it.x, it.y) }
        if (at != null && goal != null) {
            drawLine(StakeAccent, at, goal, w, pathEffect = PathEffect.dashPathEffect(floatArrayOf(10.dp.toPx(), 6.dp.toPx())))
        }
        if (goal != null) {
            drawCircle(StakeAccent.copy(alpha = 0.2f), 14.dp.toPx(), goal)
            drawCircle(StakeAccent, 9.dp.toPx(), goal, style = Stroke(w))
            val s = 14.dp.toPx()
            drawLine(StakeAccent, Offset(goal.x - s, goal.y), Offset(goal.x + s, goal.y), w)
            drawLine(StakeAccent, Offset(goal.x, goal.y - s), Offset(goal.x, goal.y + s), w)
        }
        if (here == null || at == null) return@Canvas
        // The accuracy radius: metres → drawing units → pixels.
        p.fix?.accuracy?.let { acc ->
            val r = (acc * here.unitsPerMetre / screen.view.unitsPerPixel).toFloat()
            if (r > 9.dp.toPx() && r.isFinite()) {
                drawCircle(PositionBlue.copy(alpha = 0.14f), r, at)
                drawCircle(PositionBlue.copy(alpha = 0.5f), r, at, style = Stroke(1.dp.toPx()))
            }
        }
        // The way the device faces: a cone from the dot.
        p.heading?.let { h ->
            val az = Math.toRadians(here.drawingAzimuth(h))
            val step = 1.0 / here.unitsPerMetre
            val ahead = v.pixelOf(screen, here.point.x + sin(az) * step, here.point.y + cos(az) * step) ?: return@let
            val a = atan2((ahead.y - at.y).toDouble(), (ahead.x - at.x).toDouble())
            val (len, spread) = 34.dp.toPx() to Math.toRadians(28.0)
            val cone = Path().apply {
                moveTo(at.x, at.y)
                lineTo(at.x + (len * cos(a - spread)).toFloat(), at.y + (len * sin(a - spread)).toFloat())
                lineTo(at.x + (len * cos(a + spread)).toFloat(), at.y + (len * sin(a + spread)).toFloat())
                close()
            }
            drawPath(cone, PositionBlue.copy(alpha = 0.35f))
        }
        drawCircle(Color.White, 9.dp.toPx(), at)
        drawCircle(PositionBlue, 6.5.dp.toPx(), at)
    }
}

/** Above this many recorded points the numbers are left off the drawing. */
private const val MAX_LABELS = 300

/** The position's and stakeout's cards, stacked above the tool bar. */
@Composable
fun SurveyCards(state: AppState, modifier: Modifier = Modifier) {
    val show = state.hasDrawing && state.layout == 0u
    Column(modifier.widthIn(max = 420.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        AnimatedVisibility(
            visible = show && state.stakeout != null,
            enter = expandVertically() + fadeIn(),
            exit = shrinkVertically() + fadeOut(),
        ) { StakeCard(state) }
        AnimatedVisibility(
            visible = show && (state.position.on || state.position.error != null),
            enter = expandVertically() + fadeIn(),
            exit = shrinkVertically() + fadeOut(),
        ) { PositionCard(state) }
        AnimatedVisibility(
            visible = show && (state.track.on || state.track.points.isNotEmpty()),
            enter = expandVertically() + fadeIn(),
            exit = shrinkVertically() + fadeOut(),
        ) { TrackCard(state) }
    }
}

/** The recorded track: its count, recording on or off, the GPX export, and a clear. */
@Composable
private fun TrackCard(state: AppState) {
    val t = state.track
    SurveyCard {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                stringResource(if (t.on) R.string.track_recording else R.string.track_points, t.points.size),
                Modifier.weight(1f),
                style = MaterialTheme.typography.bodyMedium,
            )
            TextButton({ state.actions.toggleTrack() }) {
                Text(stringResource(if (t.on) R.string.track_stop else R.string.track_record))
            }
            TextButton({ state.actions.exportTrack() }, enabled = t.points.isNotEmpty()) {
                Text(stringResource(R.string.track_export))
            }
            TextButton({ state.actions.clearTrack() }, enabled = t.points.isNotEmpty()) {
                Text(stringResource(R.string.track_clear))
            }
        }
        Hint(stringResource(R.string.track_hint))
    }
}

@Composable
private fun SurveyCard(content: @Composable () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = colors.surfaceContainerHigh.copy(alpha = 0.95f),
        contentColor = colors.onSurface,
        tonalElevation = 3.dp,
        shadowElevation = 4.dp,
    ) {
        Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) { content() }
    }
}

@Composable
private fun Hint(text: String) = Text(
    text,
    style = MaterialTheme.typography.bodySmall,
    color = MaterialTheme.colorScheme.onSurfaceVariant,
)

@Composable
private fun PositionCard(state: AppState) {
    val p = state.position
    val d = state.settings.coordinates
    val units = effectiveUnits(state.geoInfo, state.drawingGeo)
    val here = p.here
    val fix = p.fix
    SurveyCard {
        when {
            p.error != null -> Row(verticalAlignment = Alignment.CenterVertically) {
                Text(p.error, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
                // Off (a refused permission): just the message goes; on: the position stops.
                TextButton({ if (p.on) state.actions.togglePosition() else state.position = PositionState() }) {
                    Text(stringResource(R.string.done))
                }
            }
            fix == null -> Row(verticalAlignment = Alignment.CenterVertically) {
                CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                Spacer(Modifier.width(10.dp))
                Text(stringResource(R.string.position_waiting), style = MaterialTheme.typography.bodyMedium)
            }
            here == null -> {
                Text(stringResource(R.string.position_not_placed), style = MaterialTheme.typography.bodyMedium)
                Row {
                    TextButton({ state.actions.showGeo() }) { Text(stringResource(R.string.coordinate_system)) }
                    if (!state.track.on && state.track.points.isEmpty()) {
                        TextButton({ state.actions.toggleTrack() }) { Text(stringResource(R.string.track_record)) }
                    }
                }
            }
            else -> {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(
                            ltr(formatPoint(here.point.x, here.point.y, here.point.z, units, d, geographic = true)),
                            style = MaterialTheme.typography.bodyMedium,
                            fontWeight = FontWeight.Medium,
                        )
                        val extra = buildList {
                            add(ltr(fixQuality(fix)))
                            if (fix.ellipsoidal && here.point.z != null) add(stringResource(R.string.height_ellipsoidal))
                        }.joinToString("  ·  ")
                        Hint(extra)
                        if (state.viewer?.isPlan() == false) Hint(stringResource(R.string.position_off_plan))
                    }
                    if (!state.track.on && state.track.points.isEmpty()) {
                        TextButton({ state.actions.toggleTrack() }) { Text(stringResource(R.string.track_record)) }
                    }
                }
            }
        }
    }
}

@Composable
private fun StakeCard(state: AppState) {
    val stake = state.stakeout ?: return
    val target = stake.target
    val here = state.position.here
    val d = state.settings.coordinates
    val units = effectiveUnits(state.geoInfo, state.drawingGeo)
    fun len(v: Double) = ltr(formatLength(v, units, d))
    SurveyCard {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                when {
                    target == null -> Text(stringResource(R.string.stake_pick), style = MaterialTheme.typography.bodyMedium)
                    here == null -> {
                        Text(ltr(formatPoint(target.x, target.y, target.z, units, d, geographic = true)), style = MaterialTheme.typography.bodyMedium)
                        Hint(stringResource(if (state.position.on) R.string.position_waiting else R.string.stake_needs_position))
                    }
                    else -> {
                        val heading = state.position.heading?.let(here::drawingAzimuth)
                        val g = stakeGuidance(here.point, target, heading)
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            g.relative?.let { rel ->
                                Text(
                                    "↑",
                                    fontSize = 26.sp,
                                    fontWeight = FontWeight.Bold,
                                    color = StakeAccent,
                                    modifier = Modifier.rotate(rel.toFloat()).padding(end = 8.dp),
                                )
                            }
                            Text(len(g.distance), fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
                        }
                        // ΔN, ΔE and the azimuth on the grid the ID Point shows (the
                        // walking directions stay on the drawing, as the heading is).
                        val grid = state.gridMap()
                        val inv = gridInverse(grid, here.point, target)
                        fun gridSigned(v: Double) = ltr(formatSignedLength(v, grid.units, d))
                        val offsets = listOf(ltr("ΔN") + " " + gridSigned(inv.dN), ltr("ΔE") + " " + gridSigned(inv.dE))
                        Text(
                            (if (d.order == AxisOrder.EastNorth) offsets.reversed() else offsets).joinToString("   "),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                        inv.azimuth?.let { Hint(ltr(formatDirection(it, d.direction))) }
                        val ahead = g.ahead
                        val right = g.right
                        if (ahead != null && right != null) {
                            // Which way to walk, from where the device faces.
                            Text(
                                stringResource(if (ahead >= 0) R.string.stake_ahead else R.string.stake_back, len(abs(ahead))) + "   " +
                                    stringResource(if (right >= 0) R.string.stake_right else R.string.stake_left, len(abs(right))),
                                style = MaterialTheme.typography.bodyMedium,
                            )
                        }
                        g.cutFill?.let { cf ->
                            Text(
                                stringResource(if (cf >= 0) R.string.stake_fill else R.string.stake_cut, len(abs(cf))),
                                style = MaterialTheme.typography.bodyMedium,
                                fontWeight = FontWeight.Medium,
                            )
                        }
                    }
                }
            }
            TextButton({ state.actions.toggleStakeout() }) { Text(stringResource(R.string.done)) }
        }
    }
}

/** A length with its sign always written: `+1.200 m`, `-0.400 m`. */
internal fun formatSignedLength(value: Double, units: DrawingUnits, display: CoordinateDisplay): String {
    val s = formatLength(value, units, display)
    return if (s.startsWith("-")) s else "+$s"
}

/** A number and code for a point at the position; the number counts on from the last. */
@Composable
fun RecordPointSheet(state: AppState) {
    val recorded = state.recorded
    var number by rememberSaveable { mutableStateOf(nextPointNumber(recorded)) }
    var code by rememberSaveable { mutableStateOf(recorded.lastOrNull()?.code.orEmpty()) }
    val here = state.position.here
    val fix = state.position.fix
    val d = state.settings.coordinates
    val units = effectiveUnits(state.geoInfo, state.drawingGeo)
    ModalBottomSheet(
        onDismissRequest = { state.actions.dismissSheet() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    ) {
        Column(Modifier.padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(stringResource(R.string.tool_record_point), style = MaterialTheme.typography.headlineSmall)
            if (here != null && fix != null) {
                Text(ltr(formatPoint(here.point.x, here.point.y, here.point.z, units, d, geographic = true)), style = MaterialTheme.typography.bodyMedium)
                Hint(ltr(fixQuality(fix)))
            } else {
                Hint(stringResource(R.string.position_waiting))
            }
            OutlinedTextField(
                number, { number = it },
                label = { Text(stringResource(R.string.point_number)) },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                code, { code = it },
                label = { Text(stringResource(R.string.point_code)) },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                modifier = Modifier.fillMaxWidth(),
            )
            Hint(stringResource(R.string.point_file_hint, ltr(state.drawingKey?.let(::pointFileName).orEmpty())))
            Button(
                onClick = { state.actions.recordPoint(number, code) },
                enabled = here != null && number.isNotBlank(),
                modifier = Modifier.align(Alignment.End),
            ) { Text(stringResource(R.string.record)) }
        }
        Spacer(Modifier.height(24.dp))
    }
}
