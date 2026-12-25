package app.rustycrew

import android.app.Activity
import android.content.Intent
import android.os.Bundle

/**
 * Takes a pairing link to the list of machines. The list cannot take links itself: it would then
 * have to be a single instance, and its icon would close the machine that is open over it.
 */
class LinkActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val flags = Intent.FLAG_ACTIVITY_NEW_TASK or
            Intent.FLAG_ACTIVITY_CLEAR_TOP or
            Intent.FLAG_ACTIVITY_SINGLE_TOP
        startActivity(Intent(this, MachinesActivity::class.java).setData(intent.data).addFlags(flags))
        finish()
    }
}
