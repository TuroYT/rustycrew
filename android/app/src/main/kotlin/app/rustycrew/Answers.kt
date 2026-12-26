package app.rustycrew

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.PowerManager
import app.rustycrew.core.Answered
import app.rustycrew.core.CoreException
import app.rustycrew.core.PhoneNotice
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async

private const val MACHINE_NAME = "machine_name"
private const val TITLE = "title"
private const val COMMAND = "command"
private const val FOLDER = "folder"
private const val REASON = "reason"

/** Longer than an answer takes. The system lets go by itself after it. */
private const val ANSWER_MS = 30_000L

/** A command that waits for a yes or a no. */
data class Asked(
    val machine: String,
    val thread: String,
    val request: String,
    val machineName: String,
    val title: String,
    val command: String,
    val folder: String,
    val reason: String?,
) {
    /** The address tells the intents of two requests apart. */
    fun intent(context: Context, to: Class<*>): Intent {
        val address = Uri.Builder().scheme("rustycrew").authority("request")
            .appendPath(machine).appendPath(thread).appendPath(request).build()
        return Intent(context, to).setData(address)
            .putExtra(MACHINE_NAME, machineName)
            .putExtra(TITLE, title)
            .putExtra(COMMAND, command)
            .putExtra(FOLDER, folder)
            .putExtra(REASON, reason)
    }

    companion object {
        /** `null` when the thread has to be opened for it. */
        fun of(notice: PhoneNotice): Asked? {
            val request = notice.request ?: return null
            val command = notice.command ?: return null
            return Asked(
                notice.machine, notice.thread, request, notice.machineName, notice.title,
                command.text, command.folder, command.reason,
            )
        }

        fun of(intent: Intent): Asked? {
            val (machine, thread, request) =
                intent.data?.pathSegments?.takeIf { it.size == 3 } ?: return null
            return Asked(
                machine, thread, request,
                intent.getStringExtra(MACHINE_NAME) ?: return null,
                intent.getStringExtra(TITLE) ?: return null,
                intent.getStringExtra(COMMAND) ?: return null,
                intent.getStringExtra(FOLDER) ?: return null,
                intent.getStringExtra(REASON),
            )
        }
    }
}

/**
 * Sends each answer once, also when its screen is left meanwhile. Nothing is kept for later: the
 * core gives up after 20 seconds, and the machine refuses what comes after that. Used on the main thread.
 */
class Answers(private val app: RustyCrewApp, private val scope: CoroutineScope) {
    private class Going(val allow: Boolean, val answered: Deferred<Answered>)

    private val going = HashMap<Asked, Going>()

    suspend fun give(asked: Asked, allow: Boolean): Answered {
        val before = going[asked] ?: send(asked, allow)
        val answered = before.answered.await()
        // The other button was faster.
        return if (before.allow == allow || answered != Answered.Given) answered else Answered.NoLonger
    }

    private fun send(asked: Asked, allow: Boolean): Going {
        val notices = Notices(app)
        notices.answering(asked, allow)
        val awake = app.getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "RustyCrew:answering")
        awake.acquire(ANSWER_MS)
        val answered = scope.async(Dispatchers.Main) {
            val answered = try {
                app.core.await().answer(asked.machine, asked.thread, asked.request, allow)
            } catch (error: CoreException) {
                Answered.NotSent(error.message.orEmpty())
            } finally {
                going.remove(asked)
                if (awake.isHeld) awake.release()
            }
            notices.answered(asked, answered)
            answered
        }
        return Going(allow, answered).also { going[asked] = it }
    }
}

/** What to tell when an answer was not taken. */
internal fun Context.words(answered: Answered): String = when (answered) {
    Answered.Given -> ""
    Answered.NoLonger -> getString(R.string.no_longer_waiting)
    is Answered.NotSent -> getString(R.string.not_sent, answered.problem)
    is Answered.Unsure -> getString(R.string.not_confirmed, answered.problem)
}
