package ir.behinlabs.cadviewer

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Locale
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.hypot
import uniffi.dwg_android.SnapKind

/** The measure tool's colour. */
private val MeasureAccent = Color(0xFFFFA000)

/** What the measure tool asks for, and a way out (and, for an area or an angle, back a step). */
@Composable
fun MeasurePrompt(state: AppState, modifier: Modifier = Modifier) {
    val colors = MaterialTheme.colorScheme
    AnimatedVisibility(
        visible = state.measuring,
        modifier = modifier,
        enter = fadeIn() + scaleIn(),
        exit = fadeOut() + scaleOut(),
    ) {
        Surface(
            shape = CircleShape,
            color = colors.surfaceContainerHigh.copy(alpha = 0.92f),
            contentColor = colors.onSurface,
        ) {
            Row(
                Modifier.horizontalScroll(rememberScrollState()).padding(start = 14.dp, end = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val area = state.measureMode == MeasureMode.Area
                val angle = state.measureMode == MeasureMode.Angle
                val plan = state.measureAngle?.let { abs(it.elevation - 90.0) < 1e-6 } ?: true
                Text(
                    when {
                        area -> stringResource(R.string.measure_area_prompt)
                        angle -> stringResource(
                            when (state.measure.size) {
                                0 -> R.string.measure_angle_first
                                1 -> R.string.measure_angle_vertex
                                2 -> R.string.measure_angle_second
                                else -> R.string.measure_again
                            },
                        )
                        state.measure.isEmpty() -> stringResource(R.string.measure_first)
                        state.measure.size == 1 -> stringResource(R.string.measure_second)
                        else -> stringResource(R.string.measure_again)
                    },
                    style = MaterialTheme.typography.labelLarge,
                )
                if ((area || angle) && state.measure.isNotEmpty()) {
                    TextButton({ state.actions.undoMeasure() }, contentPadding = PaddingValues(horizontal = 10.dp)) {
                        Text(stringResource(R.string.undo))
                    }
                }
                val complete = when {
                    area -> state.measure.size >= 3
                    angle -> state.measure.size == 3
                    else -> state.measure.size == 2
                }
                if (complete && state.layout == 0u && plan) {
                    TextButton({ state.actions.keepMeasure() }, contentPadding = PaddingValues(horizontal = 10.dp)) {
                        Text(stringResource(R.string.measure_keep))
                    }
                }
                if (state.savedMeasures.isNotEmpty() && state.layout == 0u) {
                    TextButton({ state.actions.clearSavedMeasures() }, contentPadding = PaddingValues(horizontal = 10.dp)) {
                        Text(stringResource(R.string.measure_clear_kept))
                    }
                }
                val done = when {
                    area -> state.actions::toggleArea
                    angle -> state.actions::toggleAngle
                    else -> state.actions::toggleMeasure
                }
                TextButton({ done() }, contentPadding = PaddingValues(horizontal = 10.dp)) {
                    Text(stringResource(R.string.done))
                }
            }
        }
    }
}

/** A snap marker of `kind` (see [snapGlyph]) centred at `p`, `r` across half. */
fun DrawScope.drawSnapGlyph(kind: SnapKind, p: Offset, r: Float, color: Color, width: Float) {
    for (s in snapGlyph(kind)) {
        drawLine(color, Offset(p.x + s[0] * r, p.y + s[1] * r), Offset(p.x + s[2] * r, p.y + s[3] * r), width)
    }
}

/** The lines of a distance's label: the main figure, then the rest (each a left-to-right island, see [ltr]). */
internal fun distanceLines(state: AppState, a: MeasurePoint, b: MeasurePoint, plan: Boolean): Pair<String, List<String>> {
    val (main, rest) = distanceLinesPlain(state, a, b, plan)
    return ltr(main) to rest.map(::ltr)
}

private fun distanceLinesPlain(state: AppState, a: MeasurePoint, b: MeasurePoint, plan: Boolean): Pair<String, List<String>> {
    val units = effectiveUnits(state.geoInfo, state.drawingGeo)
    val d = state.settings.coordinates
    fun len(v: Double) = formatLength(v, units, d)
    if (!plan) {
        // Off the plan: what the screen's plane shows (the Top view gives true distances).
        val (dx, dy) = b.x - a.x to b.y - a.y
        return len(hypot(dx, dy)) to listOf(
            "Δx ${len(dx)}   Δy ${len(dy)}   " + String.format(Locale.US, "%.1f°", Math.toDegrees(atan2(dy, dx))),
        )
    }
    // On the grid the ID Point shows: its north, its scale, its units.
    val grid = state.gridMap()
    fun glen(v: Double) = formatLength(v, grid.units, d)
    val inv = gridInverse(grid, DrawingPoint(a.x, a.y, a.z), DrawingPoint(b.x, b.y, b.z))
    val rest = mutableListOf("ΔE ${glen(inv.dE)}   ΔN ${glen(inv.dN)}")
    inv.azimuth?.let { rest += formatDirection(it, d.direction) }
    if (inv.dZ != null) {
        val grade = inv.gradePercent?.let { String.format(Locale.US, "   %+.2f%%", it) }.orEmpty()
        rest += "ΔZ ${glen(inv.dZ)}   ⟋ ${glen(inv.slope!!)}$grade"
    }
    return glen(inv.horizontal) to rest
}

/** The lines of an angle's label: the angle at the second point, then in decimal degrees and its outer angle. */
internal fun angleLines(points: List<MeasurePoint>): Pair<String, List<String>>? {
    val deg = vertexAngle(points[0].x to points[0].y, points[1].x to points[1].y, points[2].x to points[2].y)
        ?: return null
    return ltr(formatAngle(deg)) to listOf(
        ltr(String.format(Locale.US, "%.4f°", deg)),
        ltr("360° − ${formatAngle(deg)}  =  ${formatAngle(360.0 - deg)}"),
    )
}

/** The arc of radius `r` at `v` from the ray to `a` to the ray to `b`, the short way round. */
private fun DrawScope.drawAngleArc(a: Offset, v: Offset, b: Offset, r: Float, width: Float, color: Color) {
    val start = Math.toDegrees(atan2((a.y - v.y).toDouble(), (a.x - v.x).toDouble())).toFloat()
    val end = Math.toDegrees(atan2((b.y - v.y).toDouble(), (b.x - v.x).toDouble())).toFloat()
    // Sweep in (-180, 180]: the interior angle.
    var sweep = (end - start) % 360f
    if (sweep > 180f) sweep -= 360f else if (sweep <= -180f) sweep += 360f
    drawArc(
        color, start, sweep, false, Offset(v.x - r, v.y - r), Size(2 * r, 2 * r), style = Stroke(width),
    )
}

/**
 * The measure tool's points, what joins them, and what they measure: for a
 * distance, the inverse on a plan (or the on-screen figures off it); for an
 * area, the ring with its area and perimeter. Drawn each frame so it follows
 * a pan or a zoom; a turn of the view ends it.
 */
@Composable
fun MeasureOverlay(state: AppState) {
    val points = state.measure
    if (points.isEmpty()) return
    val text = rememberTextMeasurer()
    var tick by remember { mutableLongStateOf(0L) }
    LaunchedEffect(Unit) {
        while (true) {
            withFrameNanos { tick = it }
            // A measurement is of the view it was made in.
            if (state.viewer?.angle() != state.measureAngle) state.actions.clearMeasure()
        }
    }
    val area = state.measureMode == MeasureMode.Area
    val angle = state.measureMode == MeasureMode.Angle
    val plan = state.measureAngle?.let { abs(it.elevation - 90.0) < 1e-6 } ?: true
    val label = when {
        area && points.size >= 3 -> {
            val (a, perimeter) = polygonAreaPerimeter(points.map { it.x to it.y })
            val units = effectiveUnits(state.geoInfo, state.drawingGeo)
            // Figures as left-to-right islands: in Persian "12.300 m" must not read "m 12.300".
            ltr(formatArea(a, units, state.settings.coordinates)) to
                listOf(stringResource(R.string.perimeter, ltr(formatLength(perimeter, units, state.settings.coordinates))))
        }
        angle && points.size == 3 -> angleLines(points)
        !area && !angle && points.size == 2 -> distanceLines(state, points[0], points[1], plan)
        else -> null
    }
    Canvas(Modifier.fillMaxSize()) {
        tick.let { }
        val screen = state.viewer?.screen() ?: return@Canvas
        fun at(p: MeasurePoint): Offset =
            screen.toPixel(p.x, p.y).let { (px, py) -> Offset(px.toFloat(), py.toFloat()) }
        val width = 2.dp.toPx()
        val px = points.map(::at)
        drawMeasureShapes(if (area) MeasureMode.Area else if (angle) MeasureMode.Angle else MeasureMode.Distance, points, px, width, MeasureAccent)
        val (main, rest) = label ?: return@Canvas
        val mid = if (angle && px.size == 3) px[1] else Offset(px.sumOf { it.x.toDouble() }.toFloat() / px.size, px.sumOf { it.y.toDouble() }.toFloat() / px.size)
        drawMeasureLabel(text, main, rest, mid, size)
    }
}

/** What the points join to and mark, as the measure tool draws them (and a kept measurement reuses). */
internal fun DrawScope.drawMeasureShapes(mode: MeasureMode, points: List<MeasurePoint>, px: List<Offset>, width: Float, color: Color) {
    val area = mode == MeasureMode.Area
    val angle = mode == MeasureMode.Angle
    if (area && px.size >= 2) {
        val ring = Path().apply {
            moveTo(px[0].x, px[0].y)
            px.drop(1).forEach { lineTo(it.x, it.y) }
            close()
        }
        if (px.size >= 3) drawPath(ring, color.copy(alpha = 0.18f))
        drawPath(ring, color, style = Stroke(width))
    } else if (angle && px.size >= 2) {
        // The arms meet at the second point, the vertex.
        drawLine(color, px[1], px[0], width)
        if (px.size == 3) {
            drawLine(color, px[1], px[2], width)
            drawAngleArc(px[0], px[1], px[2], 26.dp.toPx(), width, color)
        }
    } else if (px.size == 2) {
        drawLine(color, px[0], px[1], width)
    }
    // A ring where the finger was; the snap's own marker where it snapped.
    points.zip(px).forEach { (p, o) ->
        val kind = p.kind
        if (kind != null) {
            drawCircle(color.copy(alpha = 0.22f), 10.dp.toPx(), o)
            drawSnapGlyph(kind, o, 6.dp.toPx(), color, width)
        } else {
            drawCircle(color.copy(alpha = 0.25f), 9.dp.toPx(), o)
            drawCircle(color, 7.dp.toPx(), o, style = Stroke(width))
        }
        drawCircle(color, 1.5.dp.toPx(), o)
    }
}

/** A measurement's figures in a rounded box over its middle (a kept one draws the same, dimmer). */
internal fun DrawScope.drawMeasureLabel(
    text: TextMeasurer,
    main: String,
    rest: List<String>,
    mid: Offset,
    size: Size,
) {
    val s = buildAnnotatedString {
        withStyle(SpanStyle(fontWeight = FontWeight.SemiBold, fontSize = 18.sp)) { append(main) }
        rest.forEach { append("\n"); append(it) }
    }
    val pad = 10.dp.toPx()
    val laid = text.measure(
        s,
        TextStyle(color = Color.White, fontSize = 14.sp, lineHeight = 22.sp),
        constraints = Constraints(maxWidth = (size.width - 2 * pad - 8.dp.toPx()).toInt().coerceAtLeast(1)),
    )
    val w = laid.size.width + 2 * pad
    val h = laid.size.height + 2 * pad
    val x = (mid.x - w / 2).coerceIn(4.dp.toPx(), (size.width - w - 4.dp.toPx()).coerceAtLeast(4.dp.toPx()))
    val y = (mid.y - h - 8.dp.toPx()).let { if (it < 0) mid.y + 8.dp.toPx() else it }
    drawRoundRect(Color.Black.copy(alpha = 0.78f), Offset(x, y), Size(w, h), CornerRadius(6.dp.toPx()))
    drawText(laid, topLeft = Offset(x + pad, y + pad))
}

/** The measurements kept for this drawing, drawn while the view is a plan of the model. */
@Composable
fun SavedMeasuresOverlay(state: AppState) {
    val saved = state.savedMeasures
    if (saved.isEmpty() || !state.hasDrawing || state.unloading || state.layout != 0u) return
    val text = rememberTextMeasurer()
    var tick by remember { mutableLongStateOf(0L) }
    LaunchedEffect(Unit) {
        while (true) withFrameNanos { tick = it }
    }
    // The figures are worked out as it draws, so a change of placement reads true.
    val labels = saved.map { m -> savedLabel(state, m) }
    Canvas(Modifier.fillMaxSize()) {
        tick.let { }
        val v = state.viewer ?: return@Canvas
        if (abs(v.angle().elevation - 90.0) >= 1e-6) return@Canvas
        val screen = v.screen() ?: return@Canvas
        val width = 1.5.dp.toPx()
        val color = MeasureAccent.copy(alpha = 0.85f)
        saved.zip(labels).forEach { (m, label) ->
            val px = m.points.map { p ->
                val vp = v.viewPointOf(p.x, p.y) ?: return@forEach
                screen.toPixel(vp.first, vp.second).let { (a, b) -> Offset(a.toFloat(), b.toFloat()) }
            }
            if (px.isEmpty()) return@forEach
            drawMeasureShapes(m.mode, m.points, px, width, color)
            val (main, rest) = label ?: return@forEach
            val mid = if (m.mode == MeasureMode.Angle && px.size == 3) px[1]
            else Offset(px.sumOf { it.x.toDouble() }.toFloat() / px.size, px.sumOf { it.y.toDouble() }.toFloat() / px.size)
            drawMeasureLabel(text, main, rest, mid, size)
        }
    }
}

/** A kept measurement's figures, the same ones the live tool shows. */
@Composable
private fun savedLabel(state: AppState, m: SavedMeasure): Pair<String, List<String>>? = when {
    m.mode == MeasureMode.Distance && m.points.size == 2 -> distanceLines(state, m.points[0], m.points[1], true)
    m.mode == MeasureMode.Angle && m.points.size == 3 -> angleLines(m.points)
    m.mode == MeasureMode.Area && m.points.size >= 3 -> {
        val (a, perimeter) = polygonAreaPerimeter(m.points.map { it.x to it.y })
        val units = effectiveUnits(state.geoInfo, state.drawingGeo)
        ltr(formatArea(a, units, state.settings.coordinates)) to
            listOf(stringResource(R.string.perimeter, ltr(formatLength(perimeter, units, state.settings.coordinates))))
    }
    else -> null
}
