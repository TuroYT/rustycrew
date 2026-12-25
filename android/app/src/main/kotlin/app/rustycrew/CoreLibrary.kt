package app.rustycrew

import android.content.Context

/** The native library of `crates/mobile`. */
object CoreLibrary {
    init {
        System.loadLibrary("rustycrew_mobile")
    }

    /** Gives Android's certificate store to the core. Must run before any `Core` is made. */
    @JvmStatic
    external fun start(context: Context)
}
