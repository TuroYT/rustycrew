package app.rustycrew

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.ClipboardManager
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Insets
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.widget.FrameLayout
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.contract.ActivityResultContracts.StartActivityForResult
import androidx.webkit.JavaScriptReplyProxy
import app.rustycrew.core.CoreException
import app.rustycrew.core.Page
import app.rustycrew.core.RouteKind
import app.rustycrew.core.Session
import app.rustycrew.core.SessionState
import app.rustycrew.core.isLocalNetwork
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException

private const val ID = "id"
private const val URL = "url"
private const val THREAD = "thread"

/**
 * A short look at another app does not cost a new connection. Since Android 15 the system cuts
 * the network after some seconds: the core then waits, and tries at once on the return.
 */
private const val BACKGROUND_MS = 60_000L

/** A page that dies this soon would do it again. */
private const val CRASH_MS = 5_000L

/** One machine, in the web client that the app carries. */
// `canShowPage` checks them before there is a page.
@SuppressLint("RequiresFeature")
class MachineActivity : Screen(), PageHost {
    /** Also read by the thread that answers the page. */
    @Volatile
    private lateinit var id: String
    private lateinit var frame: FrameLayout
    private val assets by lazy { PageAssets(applicationContext.assets, app.shares) { id } }
    private var web: PageView? = null
    private var url = PAGE
    private var loadedAt = 0L
    private var forgetsHistory = false

    /** Where the page listens, once it has spoken. */
    private var page: JavaScriptReplyProxy? = null
    private var edges = Insets.NONE

    private var session: Session? = null
    private var listener: Listener? = null
    private var opening: Job? = null
    private var farewell: Job? = null

    /** What the core says, in order, from its own threads. */
    private val arrived = Channel<Pair<Listener, ByteArray>>(Channel.UNLIMITED)

    private var choosing: ValueCallback<Array<Uri>>? = null
    private val files = registerForActivityResult(StartActivityForResult()) { result ->
        val chosen = result.data.takeIf { result.resultCode == Activity.RESULT_OK }
        choosing?.onReceiveValue(chosen?.files())
        choosing = null
    }

    private val back = object : OnBackPressedCallback(false) {
        override fun handleOnBackPressed() = tell(JSONObject().put("type", "back"))
    }

    private val network = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            session?.wake()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        id = intent.getStringExtra(ID).orEmpty()
        url = savedInstanceState?.getString(URL) ?: pageOf(intent.getStringExtra(THREAD))
        frame = FrameLayout(this)
        frame.setBackgroundColor(getColor(R.color.background))
        frame.setOnApplyWindowInsetsListener { _, insets -> follow(insets) }
        setContentView(frame)
        onBackPressedDispatcher.addCallback(this, back)
        if (!canShowPage()) {
            act {
                say(getString(R.string.old_web_view), getString(R.string.old_web_view_detail))
                finish()
            }
            return
        }
        load()
        app.openMachine = this
        scope.launch { app.updates.state.collect { tellApp() } }
        scope.launch { app.watching.machines.collect { tellApp() } }
        scope.launch {
            for ((from, message) in arrived) if (from === listener) page?.postMessage(message)
        }
    }

    /** Something was shared while this page was open, or a notification was tapped. */
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val next = intent.getStringExtra(ID) ?: return
        val thread = intent.getStringExtra(THREAD)
        if (next != id) return switchTo(next, thread)
        tellShare()
        if (thread == null) return
        if (page != null) return tell(JSONObject().put("type", "open").put("thread", thread))
        url = pageOf(thread)
        web?.loadUrl(url)
    }

    override fun onStart() {
        super.onStart()
        farewell?.cancel()
        app.machineInFront = id
        getSystemService(ConnectivityManager::class.java)
            .registerDefaultNetworkCallback(network, Handler(Looper.getMainLooper()))
        if (session != null) session?.wake() else if (page != null) connect()
    }

    override fun onResume() {
        super.onResume()
        // The user may come back from a question or from the settings of Android.
        tellApp()
    }

    override fun onStop() {
        app.machineInFront = null
        getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(network)
        farewell = scope.launch {
            delay(BACKGROUND_MS)
            disconnect()
        }
        super.onStop()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString(URL, url)
    }

    override fun onDestroy() {
        if (app.openMachine === this) app.openMachine = null
        disconnect()
        unload()
        super.onDestroy()
    }

    // The page

    private fun load() {
        loadedAt = SystemClock.elapsedRealtime()
        web = pageView(this, assets, this).also {
            frame.addView(it)
            it.loadUrl(url)
        }
    }

    private fun unload() {
        page = null
        back.isEnabled = false
        web?.let {
            frame.removeView(it)
            it.destroy()
        }
        web = null
    }

    override fun onGone() {
        unload()
        if (SystemClock.elapsedRealtime() - loadedAt > CRASH_MS) return load()
        act {
            say(getString(R.string.page_stopped), getString(R.string.page_stopped_detail))
            finish()
        }
    }

    override fun onMoved(url: String) {
        this.url = url
    }

    override fun onLoaded() {
        // The addresses of the machine before this one mean nothing here.
        if (forgetsHistory) web?.clearHistory()
        forgetsHistory = false
    }

    override fun onText(text: String, page: JavaScriptReplyProxy) {
        val message = JSONObject(text)
        when (message.getString("type")) {
            "connect" -> {
                this.page = page
                tellEdges()
                scope.launch { tellMachines() }
                tellApp()
                tellShare()
                // A hidden page asks again too, after the farewell. It is connected in onStart.
                if (session != null || app.machineInFront != null) connect()
            }
            "back" -> back.isEnabled = message.getBoolean("closes")
            "look" -> {
                look(message.getBoolean("dark"))
                speak(message.optString("language"))
            }
            "machines" -> finish()
            "lock" -> setLock(message.getBoolean("on"))
            "check" -> app.updates.check()
            "update" -> act { app.updates.install(this) }
            "watch" -> setWatch(message.getBoolean("on"))
            "watch_only_waiting" -> {
                app.watching.isOnlyWaiting = message.getBoolean("on")
                tellApp()
            }
            "battery" -> act { askForBattery() }
            "notice_settings" -> openNoticeSettings()
            "paste" -> tell(JSONObject().put("type", "pasted").put("text", clipboard()))
            "plain" -> web?.typesPlainly = message.getBoolean("on")
            "taken" -> app.shares.taken(message.getString("id"))
            "switch" -> switchTo(message.getString("id"))
        }
    }

    override fun onBytes(bytes: ByteArray) {
        if (bytes.firstOrNull() == SAVE) PageFile.read(bytes)?.let(::save) else session?.send(bytes)
    }

    private fun tell(message: JSONObject) {
        page?.postMessage(message.toString())
    }

    private fun tellApp() = tell(appMessage(app.lock, app.updates).put("watch", watchMessage(app.watching)))

    private fun tellShare() {
        app.shares.waitingFor(id)?.let { tell(it.message()) }
    }

    /** The page shows the switch as the user left it, so it hears in any case what holds. */
    private fun setLock(on: Boolean) = act {
        if (on && !app.lock.isPhoneSecure()) {
            say(getString(R.string.no_screen_lock), getString(R.string.no_screen_lock_detail))
        } else if (authenticate(if (on) R.string.lock_on else R.string.lock_off)) {
            app.lock.isOn = on
            hideFromRecents()
        }
        tellApp()
    }

    /** Each permission is asked for once the user has said what it is for. */
    private fun setWatch(on: Boolean) = act {
        if (!on) {
            app.watching.turnOff()
        } else if (mayNotify()) {
            val addresses = core().machines().flatMap { it.addresses }.filter(::isLocalNetwork)
            if (addresses.isNotEmpty()) allowLocalNetwork(addresses)
            app.watching.turnOn()
            tellApp()
            if (!app.watching.isUnlimited) askForBattery()
        }
        tellApp()
    }

    private suspend fun mayNotify(): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            allow(Manifest.permission.POST_NOTIFICATIONS)
        }
        if (app.watching.isAllowed) return true
        // After two refusals Android does not ask any more.
        val detail = getString(R.string.notices_blocked_detail)
        if (ask(getString(R.string.notices_blocked), detail, R.string.open_settings)) openNoticeSettings()
        return false
    }

    private fun openNoticeSettings() = startActivity(
        Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, packageName),
    )

    /**
     * Store rules frown on this question. An app that has to say at once that an agent waits is
     * what the exemption is for, and there is no push service here that could do it instead.
     */
    @SuppressLint("BatteryLife")
    private suspend fun askForBattery() {
        val detail = getString(R.string.battery_detail)
        if (!ask(getString(R.string.battery), detail, R.string.continue_action)) return
        val app = Uri.fromParts("package", packageName, null)
        try {
            startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, app))
        } catch (_: ActivityNotFoundException) {
            startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
        }
    }

    private fun clipboard(): String {
        val clip = getSystemService(ClipboardManager::class.java).primaryClip
        return clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString().orEmpty()
    }

    private fun save(file: PageFile) = act {
        val outcome = try {
            keep(file)
            getString(R.string.saved, file.name)
        } catch (error: IOException) {
            getString(R.string.not_saved, file.name, why(error))
        }
        Toast.makeText(this, outcome, Toast.LENGTH_LONG).show()
    }

    override fun chooseFiles(intent: Intent, chosen: ValueCallback<Array<Uri>>) {
        choosing?.onReceiveValue(null)
        choosing = chosen
        try {
            files.launch(intent)
        } catch (_: ActivityNotFoundException) {
            choosing = null
            chosen.onReceiveValue(null)
            Toast.makeText(this, R.string.no_file_app, Toast.LENGTH_LONG).show()
        }
    }

    override fun useMicrophone(request: PermissionRequest) {
        act {
            if (allow(Manifest.permission.RECORD_AUDIO)) {
                request.grant(arrayOf(PermissionRequest.RESOURCE_AUDIO_CAPTURE))
            } else {
                request.deny()
            }
        }
    }

    override fun openOutside(url: Uri) {
        try {
            if (url.scheme !in setOf("http", "https", "mailto")) throw ActivityNotFoundException()
            startActivity(Intent(Intent.ACTION_VIEW, url).addCategory(Intent.CATEGORY_BROWSABLE))
        } catch (_: ActivityNotFoundException) {
            val problem = getString(R.string.no_app_for_link, url.scheme)
            Toast.makeText(this, problem, Toast.LENGTH_LONG).show()
        }
    }

    // The edges of the screen

    /** The page draws under the bars and stops above the keyboard. */
    private fun follow(insets: WindowInsets): WindowInsets {
        val keyboard = insets.getInsets(WindowInsets.Type.ime()).bottom
        val bars = insets.getInsets(
            WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout(),
        )
        frame.setPadding(0, 0, 0, keyboard)
        edges = if (keyboard > 0) Insets.of(bars.left, bars.top, bars.right, 0) else bars
        tellEdges()
        return WindowInsets.CONSUMED
    }

    private fun tellEdges() {
        val density = resources.displayMetrics.density.toDouble()
        val message = JSONObject().put("type", "insets")
            .put("top", edges.top / density)
            .put("right", edges.right / density)
            .put("bottom", edges.bottom / density)
            .put("left", edges.left / density)
        tell(message)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        tellEdges()
    }

    /** The page has a theme of its own, which may not be the phone's. */
    private fun look(dark: Boolean) {
        val bars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
            WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        window.insetsController?.setSystemBarsAppearance(if (dark) 0 else bars, bars)
        // Seen for a moment behind a keyboard that goes away.
        frame.setBackgroundColor(getColor(if (dark) R.color.page_dark else R.color.page_light))
    }

    // The machine

    /** The page wants a connection: a new one, a fresh start on this one, or a try right now. */
    private fun connect() {
        val current = session
        if (current != null && listener?.ended == false) return current.reload()
        if (opening?.isActive == true) return
        opening = scope.launch {
            disconnect()
            val next = Listener()
            try {
                session = core().open(id, next)
                listener = next
                remember(id)
            } catch (error: CoreException) {
                say(getString(R.string.failed), error.message.orEmpty())
                finish()
            }
        }
    }

    private fun disconnect() {
        listener = null
        session?.run {
            end()
            close()
        }
        session = null
    }

    private suspend fun tellMachines() {
        val list = JSONArray()
        for (machine in core().machines()) {
            // The one that is open has just said how it is called now.
            val now = listener.takeIf { machine.id == id }
            val name = now?.name ?: machine.name
            val address = now?.route?.let(::words)
                ?: machine.addresses.firstOrNull()
                ?: words(RouteKind.CONNECT)
            list.put(JSONObject().put("id", machine.id).put("name", name).put("address", address))
        }
        tell(JSONObject().put("type", "machines").put("current", id).put("list", list))
    }

    private fun switchTo(next: String, thread: String? = null) {
        act { show(next, thread) }
    }

    private suspend fun show(next: String, thread: String?) {
        val machine = core().machines().find { it.id == next } ?: return tellMachines()
        allowLocalNetwork(machine.addresses)
        opening?.cancel()
        disconnect()
        id = next
        if (app.machineInFront != null) app.machineInFront = next
        intent.putExtra(ID, next)
        page = null
        back.isEnabled = false
        forgetsHistory = true
        url = pageOf(thread)
        web?.loadUrl(url)
    }

    private inner class Listener : Page {
        @Volatile
        var ended = false

        @Volatile
        var name: String? = null

        @Volatile
        var route: RouteKind? = null

        override fun receive(frame: ByteArray) {
            arrived.trySend(this to frame)
        }

        override fun state(state: SessionState) {
            ended = state is SessionState.Ended
            when (state) {
                is SessionState.Open -> {
                    name = state.name
                    route = state.route
                }
                is SessionState.Moved -> route = state.route
                else -> return
            }
            scope.launch { tellMachines() }
        }
    }

    companion object {
        fun intent(context: Context, machine: String, thread: String? = null): Intent =
            Intent(context, MachineActivity::class.java).putExtra(ID, machine).putExtra(THREAD, thread)
    }
}

/** Where the page shows a thread, or its start. */
private fun pageOf(thread: String?): String =
    if (thread == null) PAGE else "$PAGE/t/${Uri.encode(thread)}"

private fun Intent.files(): Array<Uri>? {
    val several = clipData?.let { clip -> List(clip.itemCount) { clip.getItemAt(it).uri } }
    return (several ?: listOfNotNull(data)).filterNotNull().toTypedArray().ifEmpty { null }
}
