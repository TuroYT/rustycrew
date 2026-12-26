package app.rustycrew

import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Bundle
import app.rustycrew.core.Answered
import app.rustycrew.core.NoticeId
import app.rustycrew.core.NoticeKind
import app.rustycrew.core.PhoneNotice
import app.rustycrew.core.WatchState
import app.rustycrew.core.Watched

private const val NEEDS = "needs"
private const val ENDED = "ended"
private const val WATCHING = "watching"

/** Of every notice: its tag says which thread and which request it is about. */
private const val NOTICE = 1

/** Of the one that Android wants for the service. */
const val WATCHING_NOTICE = 2

/** In a notice that shows a command: what it says once the phone is locked. */
private const val BRIEF = "app.rustycrew.BRIEF"

/** How long "No longer waiting" stays. */
private const val BRIEFLY_MS = 10_000L

/** What the phone shows about threads: one notification for each request, or for the end. */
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
        // Android's own choice is to show everything there.
        val text = if (isGuarded()) notice.brief else notice.text
        val shown = builder(channel)
            .setContentTitle(notice.title)
            .setContentText(text)
            .setSubText(notice.machineName)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setContentIntent(open(notice.machine, notice.thread))
            .setAutoCancel(true)
            // Said again after a restart of the app while it is still shown.
            .setOnlyAlertOnce(true)
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .setPublicVersion(public)
        if (text != notice.brief) shown.addExtras(Bundle().apply { putString(BRIEF, notice.brief) })
        Asked.of(notice)?.let { addAnswers(shown, it) }
        if (isQuiet) shown.setGroup(QUIET).setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY)
        manager.notify(tag(notice.machine, notice.thread, notice.request), NOTICE, shown.build())
    }

    /** Whether somebody else may be looking: a command can hold a password. */
    private fun isGuarded(): Boolean =
        (context.applicationContext as RustyCrewApp).lock.isOn ||
            context.getSystemService(KeyguardManager::class.java).isKeyguardLocked

    /** Takes the commands out of the notices. Approving still shows them, after the unlock. */
    fun hideCommands() {
        for (shown in manager.activeNotifications) {
            val brief = shown.notification.extras.getString(BRIEF) ?: continue
            val hidden = Notification.Builder.recoverBuilder(context, shown.notification)
                .setContentText(brief)
                .setStyle(Notification.BigTextStyle().bigText(brief))
                .setOnlyAlertOnce(true)
            hidden.extras.remove(BRIEF)
            manager.notify(shown.tag, shown.id, hidden.build())
        }
    }

    /** Both ask for the unlock first. Approving shows the whole command, which a notification may cut. */
    private fun addAnswers(shown: Notification.Builder, asked: Asked) {
        val approve = PendingIntent.getActivity(
            context,
            0,
            asked.intent(context, ApproveActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            FIXED,
        )
        val decline = PendingIntent.getForegroundService(
            context,
            0,
            asked.intent(context, WatchService::class.java).setAction(WatchService.DECLINE),
            FIXED,
        )
        for ((name, act) in listOf(R.string.approve to approve, R.string.decline to decline)) {
            shown.addAction(
                Notification.Action.Builder(null, context.getString(name), act)
                    .setAuthenticationRequired(true)
                    .build(),
            )
        }
    }

    /** While an answer is on its way, there is nothing to touch. */
    fun answering(asked: Asked, allow: Boolean) {
        val going = context.getString(if (allow) R.string.approving else R.string.declining)
        manager.notify(tag(asked), NOTICE, answer(asked, going).setOnlyAlertOnce(true).build())
    }

    fun answered(asked: Asked, answered: Answered) {
        if (answered == Answered.Given) return manager.cancel(tag(asked), NOTICE)
        val shown = answer(asked, context.words(answered))
        if (answered == Answered.NoLonger) {
            shown.setOnlyAlertOnce(true).setTimeoutAfter(BRIEFLY_MS)
        } else {
            val open = context.getString(R.string.open)
            shown.addAction(Notification.Action.Builder(null, open, open(asked.machine, asked.thread)).build())
        }
        manager.notify(tag(asked), NOTICE, shown.build())
    }

    private fun answer(asked: Asked, text: String): Notification.Builder {
        val hidden = context.getString(R.string.notice_needs)
        return builder(NEEDS)
            .setContentTitle(asked.title)
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setSubText(asked.machineName)
            .setContentIntent(open(asked.machine, asked.thread))
            .setAutoCancel(true)
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .setPublicVersion(builder(NEEDS).setContentTitle(hidden).build())
    }

    fun remove(machine: String, notice: NoticeId) =
        manager.cancel(tag(machine, notice.thread, notice.request), NOTICE)

    /** Removes what somebody has seen while the phone was away. */
    fun keep(machine: String, notices: List<NoticeId>) {
        val kept = notices.mapTo(HashSet()) { tag(machine, it.thread, it.request) }
        removeIf { it.startsWith("$machine/") && it !in kept }
    }

    /** Removes those of machines that are not in the list any more. */
    fun keepMachines(machines: List<String>) =
        removeIf { tag -> machines.none { tag.startsWith("$it/") } }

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

    private fun open(machine: String, thread: String): PendingIntent =
        PendingIntent.getActivity(context, 0, NoticeActivity.intent(context, machine, thread), FIXED)

    private companion object {
        const val QUIET = "quiet"

        /** Another app that gets hold of one can change nothing in it. */
        const val FIXED = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT

        fun tag(machine: String, thread: String, request: String?) =
            "$machine/$thread/${request.orEmpty()}"

        fun tag(asked: Asked) = tag(asked.machine, asked.thread, asked.request)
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
