package app.rustycrew

import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.os.PowerManager
import androidx.core.content.edit
import app.rustycrew.core.WatchState
import app.rustycrew.core.Watched
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONArray
import org.json.JSONObject

private const val ON = "watch"
private const val ONLY_WAITING = "watch_only_waiting"

/** The notifications of the phone: whether they are wanted, and how the watch does. */
class Watching(private val context: Context) {
    private val preferences = context.preferences()

    /** Empty while no service runs. */
    val machines = MutableStateFlow(emptyList<Watched>())

    /** The service, while it runs. */
    var service: WatchService? = null
        private set

    /** Android was asked for a service that is not there yet. */
    private var isStarting = false

    val isOn: Boolean get() = preferences.getBoolean(ON, false)

    /** Finished turns stay quiet. */
    var isOnlyWaiting: Boolean
        get() = preferences.getBoolean(ONLY_WAITING, false)
        set(on) = preferences.edit { putBoolean(ONLY_WAITING, on) }

    /** Android shows notifications of this app. */
    val isAllowed: Boolean
        get() = context.getSystemService(NotificationManager::class.java).areNotificationsEnabled()

    /** Android leaves the app its network while the phone lies still. */
    val isUnlimited: Boolean
        get() = context.getSystemService(PowerManager::class.java)
            .isIgnoringBatteryOptimizations(context.packageName)

    fun turnOn() {
        preferences.edit { putBoolean(ON, true) }
        start()
    }

    fun turnOff() {
        preferences.edit { putBoolean(ON, false) }
        // One that has yet to start ends itself: Android stops an app that calls it off.
        service?.stopSelf()
        // It ends a moment later. Turned on again before that, another one has to start.
        service = null
        Notices(context).removeAll()
    }

    /** Starts the service if it is wanted: on opening the app, after a reboot or an update. */
    fun start() {
        if (!isOn || isStarting || service != null) return
        isStarting = true
        try {
            context.startForegroundService(Intent(context, WatchService::class.java))
        } catch (_: IllegalStateException) {
            // Android refuses this from the background, apart from a few moments. The next opening
            // of the app or the next alarm that may do it starts the service.
            isStarting = false
        }
    }

    fun started(service: WatchService) {
        this.service = service
        isStarting = false
    }

    fun ended(service: WatchService) {
        if (this.service === service) this.service = null
        machines.value = emptyList()
    }
}

/** For `crates/web/src/phone/notices.rs`. */
fun watchMessage(watching: Watching): JSONObject {
    val list = JSONArray()
    for (machine in watching.machines.value) list.put(watchedMessage(machine))
    return JSONObject()
        .put("on", watching.isOn)
        .put("only_waiting", watching.isOnlyWaiting)
        .put("allowed", watching.isAllowed)
        .put("unlimited", watching.isUnlimited)
        .put("machines", list)
}

private fun watchedMessage(machine: Watched): JSONObject {
    val (state, problem) = when (val state = machine.state) {
        WatchState.Connecting -> "connecting" to null
        WatchState.Watching -> "watching" to null
        is WatchState.Waiting -> "waiting" to state.problem
        is WatchState.Ended -> "ended" to state.problem
    }
    return JSONObject().put("id", machine.machine)
        .put("name", machine.name)
        .put("state", state)
        .put("note", problem ?: machine.advice.orEmpty())
}
