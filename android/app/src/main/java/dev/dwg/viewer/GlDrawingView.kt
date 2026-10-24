package dev.dwg.viewer

import android.content.Context
import android.opengl.GLSurfaceView
import android.util.Log
import android.view.MotionEvent
import java.util.concurrent.Executors
import javax.microedition.khronos.egl.EGLConfig
import javax.microedition.khronos.opengles.GL10
import uniffi.dwg_android.Drawing
import uniffi.dwg_android.GlRenderer

/**
 * Shows a drawing on the GPU (OpenGL ES 3.0). Its buffers are built once on a
 * worker thread; panning and zooming only draw a frame. [onFailed] is called
 * (on the main thread) when this device cannot draw that way.
 */
class GlDrawingView(context: Context, private val onFailed: () -> Unit) : GLSurfaceView(context), Viewer {
    override val view get() = this
    override var drawing: Drawing? = null
        private set
    override var layout = 0u
        private set
    override var dark = false
        set(v) {
            field = v
            prepare()
        }
    override var onMessage: (String?) -> Unit = {}

    private val renderer = GlRenderer()
    private val nav = Navigator(context) { requestRender() }.apply { onDoubleTap = ::fit }
    private val worker = Executors.newSingleThreadExecutor()
    private val density = resources.displayMetrics.density
    private var fitWhenSized = false

    // The surface's size, for the GL thread.
    @Volatile
    private var surfaceSize = 0 to 0

    init {
        setEGLContextClientVersion(3)
        // A depth buffer for the surfaces of 3D solids.
        setEGLConfigChooser(8, 8, 8, 8, 24, 0)
        preserveEGLContextOnPause = true
        setRenderer(object : Renderer {
            override fun onSurfaceCreated(gl: GL10?, config: EGLConfig?) {
                if (!renderer.surfaceCreated()) {
                    post(onFailed)
                } else if (renderer.needsScene()) {
                    post(::prepare)
                }
            }

            override fun onSurfaceChanged(gl: GL10?, width: Int, height: Int) {
                surfaceSize = width to height
            }

            override fun onDrawFrame(gl: GL10?) {
                val (w, h) = surfaceSize
                try {
                    renderer.draw(w.toUInt(), h.toUInt(), nav.view, density)
                } catch (e: Exception) {
                    Log.w(MainActivity.TAG, "drawing failed", e)
                }
            }
        })
        renderMode = RENDERMODE_WHEN_DIRTY
    }

    override fun show(d: Drawing, layout: UInt) {
        drawing = d
        this.layout = layout
        prepare()
        fit()
    }

    /** Builds the GPU buffers of the drawing's layout, in the current colours. */
    private fun prepare() {
        val d = drawing ?: return
        val (l, dk) = layout to dark
        onMessage("Preparing…")
        worker.execute {
            val s = runCatching { d.gpuScene(l, dk) }
            post {
                s.onSuccess {
                    renderer.show(it)
                    onMessage(null)
                    requestRender()
                }.onFailure { failed(it) }
            }
        }
    }

    override fun fit() {
        val d = drawing ?: return
        if (width == 0 || height == 0) {
            fitWhenSized = true
            return
        }
        val l = layout
        worker.execute {
            val w = runCatching { d.initialWindow(l) }
            post { w.onSuccess(nav::fit).onFailure { failed(it) } }
        }
    }

    override fun layersChanged() = requestRender()

    override fun zoomAfterFit(f: Double) {
        nav.fitZoom = f
    }

    private fun failed(e: Throwable) {
        Log.w(MainActivity.TAG, "drawing failed", e)
        onMessage(e.message)
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        nav.width = w
        nav.height = h
        if (fitWhenSized) {
            fitWhenSized = false
            fit()
        }
        requestRender()
    }

    override fun onTouchEvent(event: MotionEvent) = nav.onTouch(event)

    override fun onGenericMotionEvent(event: MotionEvent) =
        nav.onGeneric(event) || super.onGenericMotionEvent(event)
}
