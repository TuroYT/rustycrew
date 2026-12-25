package app.rustycrew

import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.net.Network
import android.os.Bundle
import android.view.View
import android.widget.Button
import android.widget.TextView
import app.rustycrew.core.Forgotten
import app.rustycrew.core.Machine
import app.rustycrew.core.Page
import app.rustycrew.core.Session
import app.rustycrew.core.SessionState
import kotlinx.coroutines.channels.Channel

private const val ID = "id"
private const val NAME = "name"

/** One machine: connected for as long as the screen is visible. */
class MachineActivity : Screen() {
    private val id by lazy { intent.getStringExtra(ID).orEmpty() }
    private val name by lazy { intent.getStringExtra(NAME).orEmpty() }
    private lateinit var state: TextView
    private lateinit var retry: Button
    private lateinit var forget: Button
    private var session: Session? = null
    private var started = false

    /** The states come from a thread of the core, in order. */
    private val states = Channel<SessionState>(Channel.UNLIMITED)

    private val network = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            session?.wake()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val column = column()
        column.add(title(name))
        state = text(getString(R.string.connecting), color = R.color.muted_foreground)
        state.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        column.add(state)
        retry = outlineButton(R.string.retry) { session?.wake() }
        retry.visibility = View.GONE
        column.add(retry, above = 16)
        forget = dangerButton(R.string.forget, ::askToForget)
        column.add(forget, above = 32)
        act { for (next in states) show(next) }
    }

    override fun onStart() {
        super.onStart()
        started = true
        getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(network)
        act { connect() }
    }

    override fun onStop() {
        started = false
        getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(network)
        disconnect()
        super.onStop()
    }

    private suspend fun connect() {
        val opened = core().open(id, Listener(states))
        // The screen may have gone away meanwhile.
        if (!started) return opened.release()
        session = opened
    }

    private fun disconnect() {
        session?.release()
        session = null
    }

    private fun show(next: SessionState) {
        retry.visibility = if (next is SessionState.Waiting) View.VISIBLE else View.GONE
        state.text = when (next) {
            is SessionState.Connecting -> getString(R.string.connecting)
            is SessionState.Open -> getString(R.string.connected, next.address)
            is SessionState.Waiting -> getString(R.string.retrying, next.problem)
            is SessionState.Ended -> next.problem
        }
    }

    private fun askToForget() {
        act {
            val title = getString(R.string.forget_question, name)
            if (!ask(title, getString(R.string.forget_warning), R.string.forget_action)) return@act
            forget.isEnabled = false
            forget.setText(R.string.forgetting)
            disconnect()
            try {
                if (core().forget(id) == Forgotten.ONLY_HERE) {
                    val detail = getString(R.string.still_listed_detail, name)
                    say(getString(R.string.still_listed), detail)
                }
                finish()
            } finally {
                forget.isEnabled = true
                forget.setText(R.string.forget)
            }
        }
    }

    private suspend fun core() = (application as RustyCrewApp).core.await()

    companion object {
        fun intent(context: Context, machine: Machine): Intent =
            Intent(context, MachineActivity::class.java)
                .putExtra(ID, machine.id)
                .putExtra(NAME, machine.name)
    }
}

/** Says goodbye to the machine and frees the native half. */
private fun Session.release() {
    end()
    close()
}

/** The frames are for the web client, which this screen does not show yet. */
private class Listener(private val states: Channel<SessionState>) : Page {
    override fun receive(frame: ByteArray) = Unit
    override fun state(state: SessionState) {
        states.trySend(state)
    }
}
