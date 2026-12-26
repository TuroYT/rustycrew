package app.rustycrew

import android.app.Activity
import android.os.Bundle

/**
 * Takes a pairing link to the list of machines. The list cannot take links itself: it would then
 * have to be a single instance, and its icon would close the machine that is open over it.
 */
class LinkActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        startActivity(MachinesActivity.intent(this).setData(intent.data))
        finish()
    }
}
