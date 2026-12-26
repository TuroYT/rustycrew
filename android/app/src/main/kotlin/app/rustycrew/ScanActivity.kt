package app.rustycrew

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import android.util.Size
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowInsets
import android.widget.FrameLayout
import android.widget.TextView
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContract
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.lifecycle.awaitInstance
import androidx.camera.view.PreviewView
import app.rustycrew.core.CoreException
import app.rustycrew.core.readPairingLink
import java.util.concurrent.Executors

private const val LINK = "link"

/** Reads the code of `rustycrew pair` with the camera. No picture is kept or sent. */
class ScanActivity : Screen() {
    private lateinit var preview: PreviewView
    private lateinit var hint: TextView
    private val reader = Executors.newSingleThreadExecutor()
    private var found = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // What the camera sees has no theme, and is black at first.
        val overPicture = SystemBarStyle.dark(Color.TRANSPARENT)
        enableEdgeToEdge(overPicture, overPicture)
        preview = PreviewView(this)
        hint = text(getString(R.string.scan_hint)).apply {
            background = outline()
            gravity = Gravity.CENTER
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
            setPadding(dp(16), dp(12), dp(16), dp(12))
        }
        val low = FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT, Gravity.BOTTOM)
        low.setMargins(dp(16), dp(16), dp(16), dp(16))
        val words = FrameLayout(this).apply { addView(hint, low) }
        words.setOnApplyWindowInsetsListener { view, insets ->
            val edges = insets.getInsets(
                WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout(),
            )
            view.setPadding(edges.left, edges.top, edges.right, edges.bottom)
            WindowInsets.CONSUMED
        }
        setContentView(FrameLayout(this).apply { addView(preview); addView(words) })
        act {
            if (allow(Manifest.permission.CAMERA)) watch() else hint.setText(R.string.no_camera)
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        reader.shutdown()
    }

    private suspend fun watch() {
        val cameras = ProcessCameraProvider.awaitInstance(this)
        val shown = Preview.Builder().build().apply { surfaceProvider = preview.surfaceProvider }
        // The default of 640 x 480 only reads a code that fills the picture.
        val size = ResolutionStrategy(
            Size(1280, 960),
            ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER,
        )
        val read = ImageAnalysis.Builder()
            .setResolutionSelector(ResolutionSelector.Builder().setResolutionStrategy(size).build())
            .build()
        read.setAnalyzer(reader) { picture -> picture.use(::look) }
        try {
            cameras.bindToLifecycle(this, CameraSelector.DEFAULT_BACK_CAMERA, shown, read)
        } catch (_: IllegalArgumentException) {
            hint.setText(R.string.no_camera)
        }
    }

    private fun look(picture: ImageProxy) {
        val plane = picture.planes[0]
        val grey = ByteArray(plane.buffer.remaining()).also(plane.buffer::get)
        val text = readQrCode(grey, plane.rowStride, picture.width, picture.height) ?: return
        val isLink = try {
            readPairingLink(text)
            true
        } catch (_: CoreException) {
            false
        }
        runOnUiThread { take(text, isLink) }
    }

    private fun take(text: String, isLink: Boolean) {
        if (found || isFinishing) return
        if (!isLink) return hint.setText(R.string.other_code)
        found = true
        setResult(RESULT_OK, Intent().putExtra(LINK, text))
        finish()
    }

    /** Gives the link, or `null` when the user went back. */
    object Contract : ActivityResultContract<Unit, String?>() {
        override fun createIntent(context: Context, input: Unit) =
            Intent(context, ScanActivity::class.java)

        override fun parseResult(resultCode: Int, intent: Intent?): String? =
            intent?.getStringExtra(LINK).takeIf { resultCode == Activity.RESULT_OK }
    }
}
