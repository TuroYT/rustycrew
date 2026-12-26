package app.rustycrew

import android.app.AlarmManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock
import app.rustycrew.core.CoreException
import app.rustycrew.core.NoticeId
import app.rustycrew.core.NoticeKind
import app.rustycrew.core.PhoneNotice
import app.rustycrew.core.Watch
import app.rustycrew.core.WatchState
import app.rustycrew.core.Watched
import app.rustycrew.core.Watcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch

/** Finds connections that died without a word, also while the phone lies still. */
private const val ALARM_MS = 15 * 60 * 1000L

/** Longer than a check of all machines takes. The system lets go by itself after it. */
private const val CHECK_MS = 35_000L

/** Longer than one try to reach a machine takes. */
private const val CONNECT_MS = 15_000L

/** Stays connected to every machine while no screen is open, for the notifications. */
class WatchService : Service(), Watcher {
    private val scope: CoroutineScope = MainScope()
    private val app get() = application as RustyCrewApp
    private val notices by lazy { Notices(this) }
    private val connecting by lazy { wakeLock("connecting") }
    private val checking by lazy { wakeLock("checking") }
    private var watch: Watch? = null

    /** A check that waits: several reasons at once need only one. */
    private val checks = Channel<Unit>(Channel.CONFLATED)

    private val network = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) = check()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        app.watching.started(this)
        notices.prepare()
        showInFront()
        setAlarm()
        scope.launch {
            try {
                watch = app.core.await().watch(this@WatchService)
            } catch (_: CoreException) {
                // The list of machines cannot be read. Every screen of the app says why.
                return@launch stopSelf()
            }
            launch { app.screens.collect { watch?.front(it > 0) } }
            getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(network)
            for (check in checks) {
                watch?.check()
                if (checks.isEmpty) checking.let { if (it.isHeld) it.release() }
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Android wants it after each start in the foreground.
        showInFront()
        // Turned off again before it came to this.
        if (!app.watching.isOn) stopSelf()
        // Android does not give an intent again after a crash, so no answer is sent later.
        intent?.takeIf { it.action == DECLINE }?.let(Asked::of)?.let { asked ->
            scope.launch { app.answers.give(asked, allow = false) }
        }
        return START_STICKY
    }

    override fun onDestroy() {
        getSystemService(AlarmManager::class.java).cancel(alarm(this))
        if (watch != null) {
            getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(network)
        }
        scope.cancel()
        watch?.run {
            end()
            close()
        }
        listOf(connecting, checking).filter { it.isHeld }.forEach { it.release() }
        app.watching.ended(this)
        // Something may have been told since the switch was turned off.
        if (!app.watching.isOn) notices.removeAll()
        super.onDestroy()
    }

    /** Asks every machine for a sign of life, and keeps the phone awake until the answers. */
    fun check() {
        checking.acquire(CHECK_MS)
        checks.trySend(Unit)
    }

    fun rang() {
        setAlarm()
        check()
    }

    private fun showInFront() {
        val notice = notices.watching(app.watching.machines.value)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(WATCHING_NOTICE, notice, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(WATCHING_NOTICE, notice)
        }
    }

    private fun setAlarm() = getSystemService(AlarmManager::class.java).setAndAllowWhileIdle(
        AlarmManager.ELAPSED_REALTIME_WAKEUP,
        SystemClock.elapsedRealtime() + ALARM_MS,
        alarm(this),
    )

    private fun wakeLock(name: String): PowerManager.WakeLock =
        getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "RustyCrew:$name")
            .apply { setReferenceCounted(false) }

    // What the core says, from its own threads. In order, and nothing once the service has ended.

    private fun later(act: () -> Unit) {
        scope.launch { act() }
    }

    override fun tell(notice: PhoneNotice) = later {
        if (!app.watching.isOnlyWaiting || notice.kind != NoticeKind.FINISHED) {
            notices.show(notice, isQuiet = app.machineInFront == notice.machine)
        }
    }

    override fun seen(machine: String, notice: NoticeId) = later { notices.remove(machine, notice) }

    override fun keep(machine: String, notices: List<NoticeId>) = later {
        this.notices.keep(machine, notices)
    }

    override fun changed(machines: List<Watched>) {
        if (machines.any { it.state == WatchState.Connecting }) {
            connecting.acquire(CONNECT_MS)
        } else if (connecting.isHeld) {
            connecting.release()
        }
        later {
            app.watching.machines.value = machines
            notices.keepMachines(machines.map { it.machine })
            notices.showWatching(machines)
        }
    }

    companion object {
        const val DECLINE = "app.rustycrew.DECLINE"

        fun alarm(context: Context): PendingIntent = PendingIntent.getBroadcast(
            context,
            0,
            Intent(context, WatchReceiver::class.java).setAction(WatchReceiver.ALARM),
            PendingIntent.FLAG_IMMUTABLE,
        )
    }
}

/** The alarm, and what ends a service without the user: a reboot or an update of the app. */
class WatchReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action !in REASONS) return
        val watching = (context.applicationContext as RustyCrewApp).watching
        watching.service?.rang() ?: watching.start()
    }

    companion object {
        const val ALARM = "app.rustycrew.ALARM"
        private val REASONS =
            setOf(ALARM, Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED)
    }
}
