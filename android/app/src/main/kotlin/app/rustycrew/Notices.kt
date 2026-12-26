package app.rustycrew

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import app.rustycrew.core.NoticeKind
import app.rustycrew.core.PhoneNotice
import app.rustycrew.core.WatchState
import app.rustycrew.core.Watched

private const val NEEDS = "needs"
private const val ENDED = "ended"
private const val WATCHING = "watching"

/** Of every notice: its tag says which thread it is about. */
private const val NOTICE = 1

/** Of the one that Android wants for the service. */
const val WATCHING_NOTICE = 2

/** What the phone shows about threads, one notification for each. */
class Notices(private val context: Context) {
    private val manager = context.getSystemService(NotificationManager::class.java)

    fun prepare() {
        val channel = { id: String, name: Int, importance: Int ->
            NotificationChannel(id, context.getString(name), importance)
        }
        manager.createNotificationChannels(
            listOf(
                channel(NEEDS, R.string.channel_needs, NotificationManager.IMPORTANCE_HIGH),
                channel(ENDED, R.string.channel_ended, NotificationManager.IMPORTANCE_DEFAULT),
                channel(WATCHING, R.string.channel_watching, NotificationManager.IMPORTANCE_LOW)
                    .apply { setShowBadge(false) },
            ),
        )
    }

    /** `isQuiet`: the machine is on the screen, and its page tells it already. */
    fun show(notice: PhoneNotice, isQuiet: Boolean) {
        val waits = notice.kind == NoticeKind.APPROVAL || notice.kind == NoticeKind.QUESTION
        val channel = if (waits) NEEDS else ENDED
        val hidden = when (notice.kind) {
            NoticeKind.APPROVAL, NoticeKind.QUESTION -> R.string.notice_needs
            NoticeKind.FAILED -> R.string.notice_failed
            NoticeKind.FINISHED -> R.string.notice_finished
            NoticeKind.STOPPED -> R.string.notice_stopped
        }
        // Titles may tell what somebody works on: a locked screen says less.
        val public = builder(channel).setContentTitle(context.getString(hidden)).build()
        val shown = builder(channel)
            .setContentTitle(notice.title)
            .setContentText(notice.text)
            .setSubText(notice.machineName)
            .setContentIntent(open(notice))
            .setAutoCancel(true)
            // Said again after a restart of the app while it is still shown.
            .setOnlyAlertOnce(true)
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .setPublicVersion(public)
        if (isQuiet) shown.setGroup(QUIET).setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY)
        manager.notify(tag(notice.machine, notice.thread), NOTICE, shown.build())
    }

    fun remove(machine: String, thread: String) = manager.cancel(tag(machine, thread), NOTICE)

    /** Removes those of threads that somebody has seen while the phone was away. */
    fun keep(machine: String, threads: List<String>) {
        val kept = threads.mapTo(HashSet()) { tag(machine, it) }
        removeIf { it.startsWith(tag(machine, "")) && it !in kept }
    }

    /** Removes those of machines that are not in the list any more. */
    fun keepMachines(machines: List<String>) =
        removeIf { tag -> machines.none { tag.startsWith(tag(it, "")) } }

    fun removeAll() = removeIf { true }

    private fun removeIf(old: (String) -> Boolean) {
        for (shown in manager.activeNotifications) {
            if (shown.id == NOTICE && old(shown.tag.orEmpty())) manager.cancel(shown.tag, NOTICE)
        }
    }

    /** What Android shows as long as the service runs. */
    fun watching(machines: List<Watched>): Notification {
        val summary = Summary.of(machines)
        val list = Intent(context, MachinesActivity::class.java).addFlags(TO_THE_APP)
        return builder(WATCHING)
            .setContentTitle(title(summary))
            .setContentText(summary.away.joinToString().takeIf { it.isNotEmpty() }
                ?.let { context.getString(R.string.not_reached, it) })
            .setContentIntent(PendingIntent.getActivity(context, 0, list, PendingIntent.FLAG_IMMUTABLE))
            .setOngoing(true)
            .setShowWhen(false)
            .setCategory(Notification.CATEGORY_SERVICE)
            // Android would hide it for ten seconds.
            .setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
            .build()
    }

    fun showWatching(machines: List<Watched>) = manager.notify(WATCHING_NOTICE, watching(machines))

    private fun title(summary: Summary): String {
        val all = summary.all
        val there = summary.watched
        return when {
            all == 0 -> context.getString(R.string.watching_none)
            there == all -> context.resources.getQuantityString(R.plurals.watching, all, all)
            else -> context.resources.getQuantityString(R.plurals.watching_some, all, there, all)
        }
    }

    private fun builder(channel: String) = Notification.Builder(context, channel)
        .setSmallIcon(R.drawable.ic_notice)
        .setColor(context.getColor(R.color.primary))
        // A watch would only repeat it, and cannot answer.
        .setLocalOnly(true)

    private fun open(notice: PhoneNotice): PendingIntent {
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        return PendingIntent.getActivity(context, 0, NoticeActivity.intent(context, notice), flags)
    }

    private companion object {
        const val QUIET = "quiet"

        fun tag(machine: String, thread: String) = "$machine/$thread"
    }
}

/** How many machines are watched, and the names of those that are not. */
internal data class Summary(val all: Int, val watched: Int, val away: List<String>) {
    companion object {
        fun of(machines: List<Watched>): Summary {
            // A new connection takes a moment: that is not worth a word.
            val away = machines.filter { it.state is WatchState.Waiting || it.state is WatchState.Ended }
            return Summary(machines.size, machines.size - away.size, away.map { it.name })
        }
    }
}
