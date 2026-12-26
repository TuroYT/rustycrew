package app.rustycrew

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle

/** Leads from a notification to its thread, in the page that is open or in a new one. */
class NoticeActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val (machine, thread) = intent.data?.pathSegments?.takeIf { it.size == 2 } ?: return finish()
        startActivity(
            if ((application as RustyCrewApp).openMachine != null) {
                MachineActivity.intent(this, machine, thread).addFlags(TO_THE_APP)
            } else {
                MachinesActivity.intent(this, machine, thread)
            },
        )
        finish()
    }

    companion object {
        /** The address tells the intents of two threads apart. */
        fun intent(context: Context, machine: String, thread: String): Intent {
            val address = Uri.Builder().scheme("rustycrew").authority("thread")
                .appendPath(machine).appendPath(thread).build()
            return Intent(context, NoticeActivity::class.java).setData(address)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
    }
}
