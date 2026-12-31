package app.rustycrew

import android.app.Application
import android.content.Context
import android.content.SharedPreferences
import android.content.res.Configuration
import android.os.Build
import app.rustycrew.core.Core
import app.rustycrew.core.setLanguage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import java.io.File

private const val PREFERENCES = "app"

fun Context.preferences(): SharedPreferences = getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)

/** Holds what the screens share: the one core of the process, the lock, updates. */
class RustyCrewApp : Application() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /** Loading reads the Keystore, so it does not run on the main thread. */
    val core: Deferred<Core> by lazy {
        scope.async(start = CoroutineStart.LAZY) {
            CoreLibrary.start(this@RustyCrewApp)
            val name = getString(R.string.phone_name, Build.MODEL)
            setLanguage(getString(R.string.language))
            val app = this@RustyCrewApp
            Core(name, PhoneKeys(app), PhoneVault(File(filesDir, "machines"), app))
        }
    }

    /** The core writes sentences too, in the language of the app's own. */
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        // Before that, it learns the language as it starts.
        if (core.isActive || core.isCompleted) setLanguage(getString(R.string.language))
    }

    val lock by lazy { AppLock(this) }
    val updates by lazy { Updates(this, scope) }
    val answers by lazy { Answers(this, scope) }
    val watching by lazy { Watching(this) }
    val shares by lazy { Shares(File(cacheDir, "shared")) }

    /** The machine that has a page now, on the screen or behind another app. */
    var openMachine: MachineActivity? = null

    /** The machine on the screen now. */
    var machineInFront: String? = null

    /** How many screens of the app are shown. */
    val screens = MutableStateFlow(0)
}
