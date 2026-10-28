package ir.behinlabs.cadviewer

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.scale
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private val Background = Color(0xFF2E5398)
private val Amber = Color(0xFFFFB300)
private const val MainMs = 1900
private const val ExitMs = 240

/** Parses one subpath of the launcher icon's 108-unit canvas. */
private fun icon(d: String): Path = PathParser().parsePathString(d).toPath()

/** A path drawn on from its start: its geometry, length and the stroke it is drawn with. */
private class Trace(val path: Path, val width: Float, val color: Color, val cap: StrokeCap = StrokeCap.Butt) {
    private val measure = PathMeasure().apply { setPath(path, false) }
    private val length = measure.length
    private val part = Path()

    fun DrawScope.draw(progress: Float, scale: Float) {
        if (progress <= 0f) return
        part.rewind()
        measure.getSegment(0f, length * progress, part, true)
        scale(scale, pivot = Offset.Zero) {
            drawPath(part, color, style = Stroke(width, cap = cap, join = StrokeJoin.Round))
        }
    }
}

/** The 0..1 share of [t] spent between [from] and [to], eased. */
private fun stage(t: Float, from: Float, to: Float): Float =
    FastOutSlowInEasing.transform(((t - from) / (to - from)).coerceIn(0f, 1f))

/**
 * The launch animation, drawn over the app on a cold start: the part is traced
 * as on a drawing board, dimensioned, then named with the app's version.
 * Starts on the system splash's flat colour so the hand-over cannot be seen.
 * A tap skips it.
 */
@Composable
fun SplashOverlay(version: String, onDone: () -> Unit) {
    val timeline = remember { Animatable(0f) }
    val exit = remember { Animatable(0f) }
    LaunchedEffect(Unit) {
        timeline.animateTo(1f, tween(MainMs, easing = LinearEasing))
        exit.animateTo(1f, tween(ExitMs, easing = LinearEasing))
        onDone()
    }
    val plate = remember {
        Trace(icon("M38,30H60L74,44V64A4,4 0,0 1,70 68H38A4,4 0,0 1,34 64V34A4,4 0,0 1,38 30Z"), 3.2f, Color.White, StrokeCap.Round)
    }
    val bore = remember { Trace(icon("M41,49a8,8 0,1 0,16 0a8,8 0,1 0,-16 0Z"), 3.2f, Color.White) }
    val pin = remember { Trace(icon("M61,58a3,3 0,1 0,6 0a3,3 0,1 0,-6 0Z"), 2.4f, Color.White) }
    val centre = remember {
        listOf("M49,36.5V61.5", "M36.5,49H61.5").map { Trace(icon(it), 1.6f, Amber, StrokeCap.Round) }
    }
    val dimension = remember {
        listOf("M34,71.5V79", "M74,71.5V79", "M40,76H68").map { Trace(icon(it), 1.8f, Amber, StrokeCap.Round) }
    }
    val arrows = remember { icon("M35,76L41,73.2V78.8Z M73,76L67,73.2V78.8Z") }
    val platePath = remember { plate.path }

    val t = timeline.value
    val out = exit.value
    Box(
        Modifier
            .fillMaxSize()
            .graphicsLayer { alpha = 1f - out }
            .background(Background)
            .clickable(remember { MutableInteractionSource() }, indication = null, onClick = onDone),
        contentAlignment = Alignment.Center,
    ) {
        // Faint drawing-board grid over the whole screen.
        Canvas(Modifier.fillMaxSize()) {
            val grid = Color.White.copy(alpha = stage(t, 0f, 0.25f) * 0.08f)
            val step = 24.dp.toPx()
            var x = size.width / 2 % step
            while (x <= size.width) {
                drawLine(grid, Offset(x, 0f), Offset(x, size.height), 1f)
                x += step
            }
            var y = size.height / 2 % step
            while (y <= size.height) {
                drawLine(grid, Offset(0f, y), Offset(size.width, y), 1f)
                y += step
            }
        }
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
            Canvas(
                Modifier
                    .size(288.dp)
                    .scale(1f + 0.06f * out)
            ) {
                val s = size.minDimension / 108f
                scale(s, pivot = Offset.Zero) {
                    drawPath(platePath, Color.White.copy(alpha = 0.14f * stage(t, 0.40f, 0.55f)))
                }
                with(plate) { draw(stage(t, 0.05f, 0.42f), s) }
                with(bore) { draw(stage(t, 0.28f, 0.48f), s) }
                with(pin) { draw(stage(t, 0.38f, 0.52f), s) }
                centre.forEach { with(it) { draw(stage(t, 0.48f, 0.64f), s) } }
                dimension.forEach { with(it) { draw(stage(t, 0.58f, 0.76f), s) } }
                scale(s, pivot = Offset.Zero) {
                    drawPath(arrows, Amber.copy(alpha = stage(t, 0.74f, 0.82f)))
                }
            }
            val label = stage(t, 0.55f, 0.80f)
            Text(
                stringResource(R.string.app_name),
                color = Color.White,
                fontSize = 28.sp,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = 1.sp,
                modifier = Modifier
                    .graphicsLayer { translationY = (1f - label) * 16.dp.toPx() }
                    .alpha(label),
            )
            Text(
                version,
                color = Color.White.copy(alpha = 0.7f),
                fontSize = 14.sp,
                letterSpacing = 2.sp,
                modifier = Modifier
                    .graphicsLayer { translationY = (1f - stage(t, 0.62f, 0.87f)) * 12.dp.toPx() }
                    .alpha(stage(t, 0.62f, 0.87f)),
            )
            val credit = stage(t, 0.68f, 0.93f)
            val site = stringResource(R.string.website)
            val uriHandler = LocalUriHandler.current
            Text(
                stringResource(R.string.company),
                color = Color.White.copy(alpha = 0.7f),
                fontSize = 14.sp,
                modifier = Modifier
                    .padding(top = 12.dp)
                    .graphicsLayer { translationY = (1f - credit) * 12.dp.toPx() }
                    .alpha(credit),
            )
            Text(
                site,
                color = Amber,
                fontSize = 14.sp,
                textDecoration = TextDecoration.Underline,
                modifier = Modifier
                    .graphicsLayer { translationY = (1f - credit) * 12.dp.toPx() }
                    .alpha(credit)
                    .clickable { uriHandler.openUri("https://$site") }
                    .padding(8.dp),
            )
        }
    }
}
