package app.rustycrew

import android.content.Intent
import android.os.Bundle
import android.view.View
import android.widget.LinearLayout
import app.rustycrew.core.Machine
import app.rustycrew.core.RouteKind
import app.rustycrew.core.shareLimits
import java.io.IOException

/** How many files are named before they are only counted. */
private const val NAMED = 5
private const val EXCERPT = 300

/** Takes text and files from another app, and asks for which machine they are. */
class ShareActivity : Screen() {
    private lateinit var content: LinearLayout
    private var share: Share? = null
    private var isGiven = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        content = column()
        content.add(title(getString(R.string.share_title)))
        val copying = text(getString(R.string.share_copying), 14f, R.color.muted_foreground)
        content.add(copying)
        act {
            val machines = core().machines()
            val read = try {
                app.shares.read(intent, contentResolver, shareLimits())
            } catch (error: IOException) {
                say(getString(R.string.failed), getString(R.string.share_no_room, error.message))
                return@act finish()
            }
            share = read
            copying.visibility = View.GONE
            show(read, machines)
        }
    }

    override fun onDestroy() {
        if (!isGiven) share?.let(app.shares::drop)
        super.onDestroy()
    }

    private suspend fun show(share: Share, machines: List<Machine>) {
        val only = machines.singleOrNull()
        if (only != null && share.left.isEmpty() && !share.isEmpty) return give(share, only)
        for (line in lines(share)) content.add(text(line), above = 6)
        for (left in share.left) content.add(text(words(left), 14f, R.color.muted_foreground), above = 6)
        when {
            share.isEmpty -> content.add(text(getString(R.string.share_nothing)), above = 6)
            machines.isEmpty() -> {
                content.add(text(getString(R.string.share_no_machine)), above = 20)
                content.add(primaryButton(R.string.add_machine, ::addMachine), above = 12)
            }
            else -> {
                content.add(title(getString(R.string.share_where)), above = 12)
                for (machine in machines) {
                    // Two machines may have one name.
                    val label = listOfNotNull(machine.name, machine.addresses.firstOrNull() ?: words(RouteKind.CONNECT))
                    val open = outlineButton(label.joinToString("\n")) { act { give(share, machine) } }
                    content.add(open, above = 8)
                }
            }
        }
        content.add(quietButton(R.string.cancel, ::finish), above = 20)
    }

    private fun lines(share: Share): List<String> {
        val names = share.files.take(NAMED).map { it.name }
        val more = share.files.size - names.size
        val rest = if (more > 0) resources.getQuantityString(R.plurals.share_more, more, more) else null
        return listOfNotNull(share.text.trim().take(EXCERPT).ifEmpty { null }) + names + listOfNotNull(rest)
    }

    private fun words(left: LeftOut): String = when (left) {
        is LeftOut.TooLarge -> getString(R.string.share_too_large, left.name)
        is LeftOut.Unreadable -> getString(R.string.share_unreadable, left.name)
        is LeftOut.TooMany -> resources.getQuantityString(R.plurals.share_too_many, left.count, left.count)
    }

    private fun addMachine() {
        startActivity(MachinesActivity.intent(this))
        finish()
    }

    /** The page then asks for the thread. Nothing has left the phone yet. */
    private suspend fun give(share: Share, machine: Machine) {
        allowLocalNetwork(machine.addresses)
        isGiven = true
        app.shares.give(share, machine.id)
        // A page that is open keeps its files under way: it is not opened anew.
        val open = app.openMachine != null
        startActivity(
            if (open) MachineActivity.intent(this, machine.id).addFlags(TO_THE_APP)
            else MachinesActivity.intent(this, machine.id),
        )
        finish()
    }
}

/** Reaches the screens that are open, from the task of another app. */
const val TO_THE_APP =
    Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP
