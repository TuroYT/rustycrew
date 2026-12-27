package app.rustycrew

import android.app.AlertDialog
import android.Manifest
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.hardware.biometrics.BiometricManager.Authenticators
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.Bundle
import android.os.CancellationSignal
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowInsets
import android.view.WindowManager
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.core.content.edit
import app.rustycrew.core.Core
import app.rustycrew.core.CoreException
import app.rustycrew.core.RouteKind
import app.rustycrew.core.isLocalNetwork
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume

private const val LAST = "last"

/** What every screen shares: the look of the web client, questions, permissions, the core. */
abstract class Screen : ComponentActivity() {
    protected val scope: CoroutineScope = MainScope()
    protected val app get() = application as RustyCrewApp
    private var cover: View? = null
    private var asksToUnlock = false
    private var dialog: AlertDialog? = null
    /** The dialog that the lock took away, until it is opened. */
    private var hidden: AlertDialog? = null
    private var permission: CompletableDeferred<Boolean>? = null
    private val permissions = registerForActivityResult(RequestPermission()) { given ->
        permission?.complete(given)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        // Nothing of another app may cover a part of what is approved, asked or typed here.
        window.setHideOverlayWindows(true)
        // No veil over the page behind the buttons of the system.
        window.isNavigationBarContrastEnforced = false
        // The screen that asked may not be the one in front when the answer comes.
        scope.launch { app.lock.locked.collect { showLock() } }
    }

    override fun onStart() {
        super.onStart()
        app.lock.screenShown()
        app.screens.value++
        app.watching.start()
        hideFromRecents()
        showLock()
        asksToUnlock = app.lock.locked.value
    }

    // Android asks only for a screen that has come to the front.
    override fun onResume() {
        super.onResume()
        if (asksToUnlock && !app.lock.isAsking) unlock()
        asksToUnlock = false
    }

    override fun onStop() {
        app.lock.screenHidden()
        app.screens.value--
        super.onStop()
    }

    override fun onDestroy() {
        scope.cancel()
        dialog?.dismiss()
        super.onDestroy()
    }

    protected suspend fun core(): Core = app.core.await()

    // The lock

    /** With the lock on, the list of recent apps shows no conversation either. */
    protected fun hideFromRecents() {
        val isOn = app.lock.isOn
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            setRecentsScreenshotEnabled(!isOn)
        } else if (isOn) {
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
    }

    /** Leaving the app is all that can be done with a screen that is locked. */
    private val leave = object : OnBackPressedCallback(true) {
        override fun handleOnBackPressed() {
            moveTaskToBack(true)
        }
    }

    /** Covers the screen while the app is locked. What is under it gets no key and no touch. */
    private fun showLock() {
        val isLocked = app.lock.locked.value
        val content = findViewById<View>(android.R.id.content)
        content.visibility = if (isLocked) View.INVISIBLE else View.VISIBLE
        val shown = cover
        if (isLocked && shown == null) {
            // Dialogs are windows of their own, over everything here.
            hidden = dialog?.takeIf { it.isShowing }?.also { it.hide() }
            cover = lockView().also { (window.decorView as ViewGroup).addView(it, MATCH_PARENT, MATCH_PARENT) }
            onBackPressedDispatcher.addCallback(this, leave)
        } else if (!isLocked && shown != null) {
            (window.decorView as ViewGroup).removeView(shown)
            cover = null
            leave.remove()
            hidden?.show()
            hidden = null
        }
    }

    private fun lockView() = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        gravity = Gravity.CENTER
        isClickable = true
        setBackgroundColor(getColor(R.color.background))
        setPadding(dp(32), dp(32), dp(32), dp(32))
        addView(title(getString(R.string.locked)), LinearLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT))
        addView(primaryButton(R.string.unlock, ::unlock), LinearLayout.LayoutParams(dp(200), WRAP_CONTENT))
    }

    private fun unlock() {
        scope.launch {
            if (authenticate(R.string.unlock_title)) app.lock.unlock()
        }
    }

    /** Asks for the fingerprint, the face or the PIN of the phone. */
    protected suspend fun authenticate(title: Int): Boolean {
        if (app.lock.isAsking) return false
        app.lock.isAsking = true
        try {
            return suspendCancellableCoroutine { waiting ->
                val stop = CancellationSignal()
                waiting.invokeOnCancellation { stop.cancel() }
                val answer = object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        if (waiting.isActive) waiting.resume(true)
                    }

                    override fun onAuthenticationError(code: Int, message: CharSequence?) {
                        val isChoice = code == BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED ||
                            code == BiometricPrompt.BIOMETRIC_ERROR_CANCELED
                        if (!isChoice && message != null) {
                            Toast.makeText(this@Screen, message, Toast.LENGTH_LONG).show()
                        }
                        if (waiting.isActive) waiting.resume(false)
                    }
                }
                BiometricPrompt.Builder(this)
                    .setTitle(getString(title))
                    .setAllowedAuthenticators(Authenticators.BIOMETRIC_WEAK or Authenticators.DEVICE_CREDENTIAL)
                    .build()
                    .authenticate(stop, mainExecutor, answer)
            }
        } finally {
            app.lock.isAsking = false
        }
    }

    /** Nothing is asked or told over a locked screen. */
    private suspend fun unlocked() {
        app.lock.locked.first { !it }
    }

    /** A scrolling column that stays clear of the bars and the keyboard. */
    protected fun column(): LinearLayout {
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(12), dp(20), dp(20))
        }
        val scroll = ScrollView(this).apply {
            isFillViewport = true
            // Also the distance kept between a field and the keyboard.
            isVerticalFadingEdgeEnabled = true
            setFadingEdgeLength(dp(16))
            addView(column)
        }
        val frame = FrameLayout(this).apply {
            addView(scroll)
            setOnApplyWindowInsetsListener { view, insets ->
                val keyboard = insets.getInsets(WindowInsets.Type.ime()).bottom
                val edges = insets.getInsets(
                    WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout(),
                )
                // The keyboard makes the list smaller, which brings the field being filled in into view.
                view.setPadding(edges.left, edges.top, edges.right, maxOf(keyboard, edges.bottom))
                WindowInsets.CONSUMED
            }
        }
        setContentView(frame)
        return column
    }

    protected fun title(text: String) = text(text, 20f).apply {
        typeface = weight(600)
        isAccessibilityHeading = true
        setPadding(0, dp(12), 0, dp(12))
    }

    private fun weight(value: Int) = Typeface.create(resources.getFont(R.font.sans), value, false)

    protected fun text(text: String, size: Float = 16f, color: Int = R.color.foreground) =
        TextView(this).apply {
            this.text = text
            setTextSize(TypedValue.COMPLEX_UNIT_SP, size)
            setTextColor(getColor(color))
        }

    protected fun primaryButton(label: Int, onClick: () -> Unit) =
        button(getString(label), R.color.primary_foreground, fill(R.color.primary), onClick)

    protected fun outlineButton(label: Int, onClick: () -> Unit) = outlineButton(getString(label), onClick)

    protected fun outlineButton(label: String, onClick: () -> Unit) =
        button(label, R.color.foreground, outline(), onClick)

    protected fun quietButton(label: Int, onClick: () -> Unit) =
        button(getString(label), R.color.muted_foreground, outline(), onClick)

    private fun button(label: String, color: Int, shape: GradientDrawable, onClick: () -> Unit) =
        Button(this).apply {
            text = label
            isAllCaps = false
            typeface = weight(600)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            setTextColor(getColor(color))
            gravity = Gravity.CENTER
            minHeight = dp(48)
            stateListAnimator = null
            background = pressable(shape)
            setPadding(dp(16), dp(8), dp(16), dp(8))
            setOnClickListener { onClick() }
        }

    protected fun field(hint: Int, kind: Int) = EditText(this).apply {
        id = View.generateViewId()
        setHint(hint)
        // Makes it one line too. `isSingleLine` after it would show a password.
        inputType = InputType.TYPE_CLASS_TEXT or kind
        textSize = 16f
        minHeight = dp(48)
        setTextColor(getColor(R.color.foreground))
        setHintTextColor(getColor(R.color.muted_foreground))
        background = outline()
        setPadding(dp(12), 0, dp(12), 0)
    }

    protected fun LinearLayout.addField(label: Int, field: EditText) {
        val name = text(getString(label), 14f).apply { labelFor = field.id }
        add(name, above = 16)
        add(field, above = 6)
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
        cornerRadius = dp(4).toFloat()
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

    /** Asks and waits, with a field to fill in if one is given. Any other way out is a no. */
    protected suspend fun ask(title: String, message: String, yes: Int, field: EditText? = null): Boolean {
        unlocked()
        val answer = CompletableDeferred<Boolean>()
        val framed = field?.let {
            FrameLayout(this).apply {
                setPadding(dp(24), dp(12), dp(24), 0)
                addView(it, MATCH_PARENT, WRAP_CONTENT)
            }
        }
        show(
            AlertDialog.Builder(this)
                .setCustomTitle(dialogTitle(title))
                .setMessage(message)
                .setView(framed)
                .setPositiveButton(yes) { _, _ -> answer.complete(true) }
                .setNegativeButton(R.string.cancel, null)
                .setOnDismissListener { answer.complete(false) },
        )
        return answer.await()
    }

    protected suspend fun say(title: String, message: String) {
        unlocked()
        val read = CompletableDeferred<Unit>()
        show(
            AlertDialog.Builder(this)
                .setCustomTitle(dialogTitle(title))
                .setMessage(message)
                .setPositiveButton(R.string.ok, null)
                .setOnDismissListener { read.complete(Unit) },
        )
        read.await()
    }

    private fun dialogTitle(words: String) = title(words).apply {
        setPadding(dp(24), dp(20), dp(24), dp(4))
    }

    private fun show(builder: AlertDialog.Builder) {
        dialog = builder.create().apply {
            // A window of its own, which does not take this from the screen.
            window?.setHideOverlayWindows(true)
            show()
            // The styles of the system name a font of their own.
            findViewById<TextView>(android.R.id.message)?.typeface = weight(400)
            for (which in listOf(AlertDialog.BUTTON_POSITIVE, AlertDialog.BUTTON_NEGATIVE)) {
                getButton(which)?.typeface = weight(600)
            }
        }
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

    protected fun words(route: RouteKind): String = getString(
        when (route) {
            RouteKind.LOCAL_NETWORK -> R.string.route_local
            RouteKind.TAILSCALE -> R.string.route_tailscale
            RouteKind.DIRECT -> R.string.route_direct
            RouteKind.CONNECT -> R.string.route_connect
        },
    )

    /** The machine to open first the next time. */
    protected fun remember(machine: String) =
        preferences().edit { putString(LAST, machine) }

    protected fun lastMachine(): String? =
        preferences().getString(LAST, null)

    /** Runs a call of the core. What goes wrong there is written for the user. */
    protected fun act(call: suspend () -> Unit) = scope.launch {
        try {
            call()
        } catch (error: CoreException) {
            say(getString(R.string.failed), error.message.orEmpty())
        }
    }
}
