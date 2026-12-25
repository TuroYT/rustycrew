package app.rustycrew

import android.app.AlertDialog
import android.Manifest
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.os.Build
import android.os.Bundle
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowInsets
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.activity.ComponentActivity
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.core.content.edit
import app.rustycrew.core.Core
import app.rustycrew.core.CoreException
import app.rustycrew.core.isLocalNetwork
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

private const val PREFERENCES = "app"
private const val LAST = "last"

/** What every screen shares: the look of the web client, questions, permissions, the core. */
abstract class Screen : ComponentActivity() {
    protected val scope: CoroutineScope = MainScope()
    private var dialog: AlertDialog? = null
    private var permission: CompletableDeferred<Boolean>? = null
    private val permissions = registerForActivityResult(RequestPermission()) { given ->
        permission?.complete(given)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        // No veil over the page behind the buttons of the system.
        window.isNavigationBarContrastEnforced = false
    }

    override fun onDestroy() {
        scope.cancel()
        dialog?.dismiss()
        super.onDestroy()
    }

    protected suspend fun core(): Core = (application as RustyCrewApp).core.await()

    /** A scrolling column that stays clear of the bars and the keyboard. */
    protected fun column(): LinearLayout {
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(12), dp(20), dp(20))
        }
        val scroll = ScrollView(this).apply {
            isFillViewport = true
            clipToPadding = false
            addView(column)
            setOnApplyWindowInsetsListener { view, insets ->
                val edges = insets.getInsets(
                    WindowInsets.Type.systemBars() or
                        WindowInsets.Type.displayCutout() or
                        WindowInsets.Type.ime(),
                )
                view.setPadding(edges.left, edges.top, edges.right, edges.bottom)
                WindowInsets.CONSUMED
            }
        }
        setContentView(scroll)
        return column
    }

    protected fun title(text: String) = text(text, 20f).apply {
        typeface = android.graphics.Typeface.create(typeface, 600, false)
        isAccessibilityHeading = true
        setPadding(0, dp(12), 0, dp(12))
    }

    protected fun text(text: String, size: Float = 16f, color: Int = R.color.foreground) =
        TextView(this).apply {
            this.text = text
            setTextSize(TypedValue.COMPLEX_UNIT_SP, size)
            setTextColor(getColor(color))
        }

    protected fun primaryButton(label: Int, onClick: () -> Unit) =
        button(label, R.color.primary_foreground, fill(R.color.primary), onClick)

    protected fun outlineButton(label: Int, onClick: () -> Unit) =
        button(label, R.color.foreground, outline(), onClick)

    protected fun quietButton(label: Int, onClick: () -> Unit) =
        button(label, R.color.muted_foreground, outline(), onClick)

    private fun button(label: Int, color: Int, shape: GradientDrawable, onClick: () -> Unit) =
        Button(this).apply {
            setText(label)
            isAllCaps = false
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            setTextColor(getColor(color))
            gravity = Gravity.CENTER
            minHeight = dp(48)
            stateListAnimator = null
            background = pressable(shape)
            setOnClickListener { onClick() }
        }

    /** For a group that acts as a button: screen readers say so. */
    protected val asButton = object : View.AccessibilityDelegate() {
        override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
            super.onInitializeAccessibilityNodeInfo(host, info)
            info.className = Button::class.java.name
        }
    }

    protected fun pressable(shape: GradientDrawable) =
        RippleDrawable(ColorStateList.valueOf(getColor(R.color.pressed)), shape, fill(R.color.card))

    protected fun fill(color: Int) = GradientDrawable().apply {
        cornerRadius = dp(8).toFloat()
        setColor(getColor(color))
    }

    protected fun outline() = fill(R.color.card).apply {
        setStroke(dp(1), getColor(R.color.input))
    }

    protected fun LinearLayout.add(view: View, above: Int = 0) {
        val params = LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT)
        params.topMargin = dp(above)
        addView(view, params)
    }

    protected fun dp(value: Int): Int =
        TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP,
            value.toFloat(),
            resources.displayMetrics,
        ).toInt()

    /** Asks and waits. Closing the dialog in any other way is a no. */
    protected suspend fun ask(title: String, message: String, yes: Int): Boolean {
        val answer = CompletableDeferred<Boolean>()
        show(
            AlertDialog.Builder(this)
                .setTitle(title)
                .setMessage(message)
                .setPositiveButton(yes) { _, _ -> answer.complete(true) }
                .setNegativeButton(R.string.cancel, null)
                .setOnDismissListener { answer.complete(false) },
        )
        return answer.await()
    }

    protected suspend fun say(title: String, message: String) {
        val read = CompletableDeferred<Unit>()
        show(
            AlertDialog.Builder(this)
                .setTitle(title)
                .setMessage(message)
                .setPositiveButton(R.string.ok, null)
                .setOnDismissListener { read.complete(Unit) },
        )
        read.await()
    }

    private fun show(builder: AlertDialog.Builder) {
        dialog = builder.show()
    }

    protected fun allows(permission: String) =
        checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    /** Asks Android for a permission unless it is given. */
    protected suspend fun allow(permission: String): Boolean {
        if (allows(permission)) return true
        val answered = CompletableDeferred<Boolean>().also { this.permission = it }
        permissions.launch(permission)
        return answered.await()
    }

    /**
     * Whether Android 17 still has to ask before one of these addresses can be reached. A refusal
     * looks like a machine that does not answer, so this is checked before connecting.
     */
    protected fun needsLocalNetwork(addresses: List<String>): Boolean =
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.CINNAMON_BUN &&
            !allows(Manifest.permission.ACCESS_LOCAL_NETWORK) &&
            addresses.any(::isLocalNetwork)

    /** Says why first. A refusal is not the end: the machine may also be on Tailscale. */
    protected suspend fun allowLocalNetwork(addresses: List<String>) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.CINNAMON_BUN) return
        if (!needsLocalNetwork(addresses)) return
        val reason = getString(R.string.local_network_reason, addresses.first())
        if (ask(getString(R.string.local_network), reason, R.string.continue_action)) {
            allow(Manifest.permission.ACCESS_LOCAL_NETWORK)
        }
    }

    /** The machine to open first the next time. */
    protected fun remember(machine: String) =
        getSharedPreferences(PREFERENCES, MODE_PRIVATE).edit { putString(LAST, machine) }

    protected fun lastMachine(): String? =
        getSharedPreferences(PREFERENCES, MODE_PRIVATE).getString(LAST, null)

    /** Runs a call of the core. What goes wrong there is written for the user. */
    protected fun act(call: suspend () -> Unit) = scope.launch {
        try {
            call()
        } catch (error: CoreException) {
            say(getString(R.string.failed), error.message.orEmpty())
        }
    }
}
