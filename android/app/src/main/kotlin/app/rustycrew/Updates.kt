package app.rustycrew

import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageInstaller
import android.content.pm.PackageInstaller.SessionParams
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import androidx.core.content.edit
import app.rustycrew.core.CoreException
import app.rustycrew.core.Update
import app.rustycrew.core.newerRelease
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import kotlin.coroutines.coroutineContext

private const val CHECKS = "checks"
private const val CHECKED_AT = "checked_at"
private const val DAY_MS = 24 * 60 * 60 * 1000L
private const val MOST_ANSWER = 1024 * 1024
private const val ANSWERED = "app.rustycrew.INSTALLED"

sealed interface Step {
    data object Idle : Step
    data object Checking : Step
    data class Loading(val percent: Int) : Step
    data object Installing : Step
}

/** `isNews`: found by the daily check, so nobody has been told. `note`: how the last try ended. */
data class UpdateState(
    val update: Update? = null,
    val isNews: Boolean = false,
    val step: Step = Step.Idle,
    val note: String = "",
)

/** Looks for new versions among the releases on GitHub, and hands them to Android's installer. */
class Updates(private val app: RustyCrewApp, private val scope: CoroutineScope) {
    private val preferences = app.preferences()
    private val now = MutableStateFlow(UpdateState())
    val state: StateFlow<UpdateState> get() = now

    var isOn: Boolean
        get() = preferences.getBoolean(CHECKS, true)
        set(on) = preferences.edit { putBoolean(CHECKS, on) }

    /** The app came to the screen. */
    fun opened() {
        val last = preferences.getLong(CHECKED_AT, 0)
        if (isOn && isDue(System.currentTimeMillis(), last)) check(isAsked = false)
    }

    /** What goes wrong is only told to someone who asked. */
    fun check(isAsked: Boolean) {
        if (now.value.step != Step.Idle) return
        now.update { it.copy(step = Step.Checking, note = "") }
        scope.launch {
            val note = try {
                val found = find()
                now.update { it.copy(update = found, isNews = found != null && !isAsked) }
                app.getString(R.string.newest).takeIf { found == null }
            } catch (error: IOException) {
                app.getString(R.string.check_failed, error.message)
            } catch (error: CoreException) {
                error.message
            }
            now.update { it.copy(step = Step.Idle, note = note.takeIf { isAsked }.orEmpty()) }
        }
    }

    private suspend fun find(): Update? {
        app.core.await()
        val answer = withContext(Dispatchers.IO) { ask() }
        preferences.edit { putLong(CHECKED_AT, System.currentTimeMillis()) }
        return answer?.let { newerRelease(it, BuildConfig.VERSION_NAME) }
    }

    /** `null` when nothing was released yet. */
    private fun ask(): String? = open(BuildConfig.RELEASES).let { connection ->
        try {
            connection.setRequestProperty("Accept", "application/vnd.github+json")
            when (val status = connection.responseCode) {
                HttpURLConnection.HTTP_OK -> connection.inputStream.use { it.readAtMost(MOST_ANSWER) }
                HttpURLConnection.HTTP_NOT_FOUND -> null
                else -> throw IOException("GitHub answered $status")
            }
        } finally {
            connection.disconnect()
        }
    }

    /** Downloads the update and lets Android ask. Android also checks who signed it. */
    suspend fun install(screen: Activity) {
        val update = now.value.update ?: return
        if (now.value.step != Step.Idle) return
        now.update { it.copy(step = Step.Loading(0), note = "") }
        var note = ""
        try {
            val session = withContext(Dispatchers.IO) { download(update) }
            now.update { it.copy(step = Step.Installing) }
            note = commit(screen, session)
        } catch (error: IOException) {
            note = app.getString(R.string.update_failed, error.message)
        } finally {
            now.update { it.copy(step = Step.Idle, note = note) }
        }
    }

    /** Writes the file straight into a session of the installer. Returns its number. */
    private suspend fun download(update: Update): Int {
        val installer = app.packageManager.packageInstaller
        val params = SessionParams(SessionParams.MODE_FULL_INSTALL)
        params.setAppPackageName(app.packageName)
        params.setSize(update.bytes.toLong())
        val id = installer.createSession(params)
        var isWhole = false
        try {
            installer.openSession(id).use { session ->
                session.openWrite("app", 0, update.bytes.toLong()).use { file ->
                    fetch(update, file)
                    session.fsync(file)
                }
            }
            isWhole = true
        } finally {
            if (!isWhole) installer.abandonSession(id)
        }
        return id
    }

    private suspend fun fetch(update: Update, file: OutputStream) {
        val connection = open(update.url)
        try {
            val status = connection.responseCode
            if (status != HttpURLConnection.HTTP_OK) throw IOException("GitHub answered $status")
            val size = update.bytes.toLong()
            val hash = connection.inputStream.use { from ->
                from.copyWithHash(file, size) { done ->
                    val step = Step.Loading((done * 100 / size.coerceAtLeast(1)).toInt())
                    now.update { if (it.step == step) it else it.copy(step = step) }
                }
            }
            if (hash != update.hash) throw IOException(app.getString(R.string.wrong_hash))
        } finally {
            connection.disconnect()
        }
    }

    /** Waits for the end, except of a success: Android then stops the app. */
    private suspend fun commit(screen: Activity, id: Int): String {
        val answers = Channel<Intent>(Channel.UNLIMITED)
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                answers.trySend(intent)
            }
        }
        val filter = IntentFilter(ANSWERED)
        ContextCompat.registerReceiver(app, receiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        try {
            // Android writes the outcome into it.
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE
            val answer = Intent(ANSWERED).setPackage(app.packageName)
            val sender = PendingIntent.getBroadcast(app, id, answer, flags).intentSender
            app.packageManager.packageInstaller.openSession(id).use { it.commit(sender) }
            while (true) {
                val intent = answers.receive()
                when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
                    PackageInstaller.STATUS_PENDING_USER_ACTION ->
                        IntentCompat.getParcelableExtra(intent, Intent.EXTRA_INTENT, Intent::class.java)
                            ?.let(screen::startActivity)
                    PackageInstaller.STATUS_SUCCESS, PackageInstaller.STATUS_FAILURE_ABORTED -> return ""
                    else -> {
                        val why = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
                        return app.getString(R.string.install_failed, why.orEmpty())
                    }
                }
            }
        } finally {
            app.unregisterReceiver(receiver)
        }
    }
}

private fun open(url: String) = (URL(url).openConnection() as HttpURLConnection).apply {
    connectTimeout = 15_000
    readTimeout = 30_000
    // The usual one names the model of the phone.
    setRequestProperty("User-Agent", "RustyCrew")
}

/** Also due when the clock was set back, or it could wait for years. */
internal fun isDue(now: Long, last: Long): Boolean = now - last !in 0 until DAY_MS

internal fun InputStream.readAtMost(most: Int): String {
    val text = ByteArrayOutputStream()
    val part = ByteArray(16 * 1024)
    while (true) {
        val length = read(part)
        if (length < 0) return text.toString()
        text.write(part, 0, length)
        if (text.size() > most) throw IOException("the answer is too long")
    }
}

/** Copies exactly `size` bytes and returns their SHA-256. */
internal suspend fun InputStream.copyWithHash(to: OutputStream, size: Long, progress: (Long) -> Unit): String {
    val digest = MessageDigest.getInstance("SHA-256")
    val part = ByteArray(64 * 1024)
    var done = 0L
    while (true) {
        coroutineContext.ensureActive()
        val length = read(part)
        if (length < 0) break
        done += length
        if (done > size) throw IOException("the file is larger than announced")
        to.write(part, 0, length)
        digest.update(part, 0, length)
        progress(done)
    }
    if (done < size) throw IOException("the file is cut short")
    return digest.digest().joinToString("") { "%02x".format(it) }
}

/** For `crates/web/src/phone/settings.rs`. */
fun appMessage(lock: AppLock, updates: Updates): JSONObject {
    val state = updates.state.value
    val step: Any = when (val step = state.step) {
        Step.Idle -> "idle"
        Step.Checking -> "checking"
        is Step.Loading -> JSONObject().put("loading", step.percent)
        Step.Installing -> "installing"
    }
    return JSONObject().put("type", "app")
        .put("version", BuildConfig.VERSION_NAME)
        .put("lock", lock.isOn)
        .put("checks", updates.isOn)
        .put("update", state.update?.version ?: JSONObject.NULL)
        .put("news", state.isNews)
        .put("step", step)
        .put("note", state.note)
}
