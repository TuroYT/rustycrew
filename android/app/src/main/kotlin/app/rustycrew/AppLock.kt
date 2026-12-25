package app.rustycrew

import android.app.KeyguardManager
import android.content.Context
import android.os.SystemClock
import androidx.core.content.edit
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

private const val LOCK = "lock"

/** Choosing a file or reading a code elsewhere does not cost another fingerprint. */
private const val AWAY_MS = 60_000L

/**
 * Asks who holds the phone before the app shows anything. It protects the screens only: the keys
 * work without it, since the connections return while the phone is locked.
 */
class AppLock(private val context: Context) {
    private val preferences = context.preferences()
    private val absence = Absence(AWAY_MS)
    private val state = MutableStateFlow(isOn && isPhoneSecure())

    val locked: StateFlow<Boolean> get() = state

    /** Whether Android is asking now, for any of the screens. */
    var isAsking = false

    var isOn: Boolean
        get() = preferences.getBoolean(LOCK, false)
        set(on) = preferences.edit { putBoolean(LOCK, on) }

    /** Without a PIN there is nothing to ask for. Whoever removed it had to know it. */
    fun isPhoneSecure(): Boolean =
        context.getSystemService(KeyguardManager::class.java).isDeviceSecure

    fun screenShown() {
        val wasAway = absence.end(SystemClock.elapsedRealtime())
        state.value = isOn && isPhoneSecure() && (state.value || wasAway)
    }

    fun screenHidden() = absence.begin(SystemClock.elapsedRealtime())

    fun unlock() {
        state.value = false
    }
}

/** How long no screen of the app was shown. The next one appears before the last one goes. */
internal class Absence(private val most: Long) {
    private var screens = 0
    private var since: Long? = null

    fun begin(now: Long) {
        screens--
        if (screens == 0) since = now
    }

    /** Whether it was too long. */
    fun end(now: Long): Boolean {
        screens++
        val began = since ?: return false
        since = null
        return now - began >= most
    }
}
