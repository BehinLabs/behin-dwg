package ir.behinlabs.cadviewer

import androidx.activity.BackEventCompat
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.launch

/** How far the page travels, as a share of the screen's width, and how small it gets, when it is away. */
private const val TRAVEL = 0.25f
private const val SHRINK = 0.1f
private val CORNER = 32.dp

/**
 * A page over the viewer that slides in from the edge (growing from 90%, fading
 * in) and leaves the same way. The back gesture drives the same motion as it
 * is made (Android's predictive back): the page follows the finger, shrinking
 * toward the edge it was swiped from, and springs back if the gesture is let go
 * of short of a commit. The viewer is left alone underneath (a platform view
 * does not take a transform) and only dims.
 */
@Composable
fun SettingsPage(open: Boolean, onClose: () -> Unit, content: @Composable () -> Unit) {
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    // 0 away, 1 shown; follows the gesture while it is made.
    val shown = remember { Animatable(if (open) 1f else 0f) }
    // Which side the page leaves toward: +1 right, -1 left.
    var side by remember { mutableFloatStateOf(if (rtl) -1f else 1f) }
    val scope = rememberCoroutineScope()
    val motion = spring<Float>(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessMediumLow)

    LaunchedEffect(open) {
        if (open && shown.value < 0.01f) side = if (rtl) -1f else 1f
        shown.animateTo(if (open) 1f else 0f, motion)
    }

    PredictiveBackHandler(enabled = open) { events ->
        try {
            events.collect { e ->
                side = if (e.swipeEdge == BackEventCompat.EDGE_LEFT) -1f else 1f
                shown.snapTo(1f - e.progress)
            }
            onClose()
        } catch (c: CancellationException) {
            // The gesture was let go of short of a commit.
            scope.launch { shown.animateTo(1f, motion) }
            throw c
        }
    }

    // Read through a derived state: the frames of the motion only redraw the layers.
    val away by remember { derivedStateOf { shown.value <= 0.001f } }
    if (away && !open) return
    // The viewer dims as the page arrives.
    Box(
        Modifier
            .fillMaxSize()
            .graphicsLayer { alpha = shown.value }
            .background(Color.Black.copy(alpha = 0.32f)),
    )
    Box(Modifier.fillMaxSize()) {
        Box(
            Modifier
                .fillMaxSize()
                .graphicsLayer {
                    val q = shown.value
                    translationX = side * (1f - q) * size.width * TRAVEL
                    val scale = 1f - SHRINK * (1f - q)
                    scaleX = scale
                    scaleY = scale
                    alpha = (q * 3f).coerceAtMost(1f)
                    shape = RoundedCornerShape(CORNER * (1f - q))
                    clip = true
                }
                .background(MaterialTheme.colorScheme.surface)
                .pointerInput(Unit) { detectTapGestures { } },
        ) {
            content()
        }
    }
}
