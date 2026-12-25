package app.rustycrew

import android.app.Application
import android.os.Build
import app.rustycrew.core.Core
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import java.io.File

/** Holds the one core of the process. */
class RustyCrewApp : Application() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /** Loading reads the Keystore, so it does not run on the main thread. */
    val core: Deferred<Core> by lazy {
        scope.async(start = CoroutineStart.LAZY) {
            CoreLibrary.start(this@RustyCrewApp)
            val name = getString(R.string.phone_name, Build.MODEL)
            Core(name, PhoneKeys(), PhoneVault(File(filesDir, "machines")))
        }
    }
}
