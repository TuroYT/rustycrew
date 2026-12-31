package app.rustycrew

import android.content.ContentResolver
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.core.content.IntentCompat
import app.rustycrew.core.ShareLimits
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import kotlin.coroutines.coroutineContext

/** Where the page reads the files of a share. See `crates/web/src/phone/share.rs`. */
const val SHARED = "shared/"

class SharedFile(val name: String, val type: String)

/** What another app shared, copied: its permission to read ends with the screen that got it. */
class Share(val id: String, val text: String, val files: List<SharedFile>, val left: List<LeftOut>) {
    val isEmpty get() = text.isBlank() && files.isEmpty()

    fun message(): JSONObject {
        val list = JSONArray()
        for (file in files) list.put(JSONObject().put("name", file.name).put("mime", file.type))
        return JSONObject().put("type", "shared").put("id", id).put("text", text).put("files", list)
    }
}

/** A file that was not copied. */
sealed interface LeftOut {
    class TooLarge(val name: String) : LeftOut
    class Unreadable(val name: String) : LeftOut
    class TooMany(val count: Int) : LeftOut
}

/** Keeps what was shared until a page has it, or the app ends. */
class Shares(private val root: File) {
    private class Waiting(val machine: String, val share: Share)

    // Read by the threads that answer the page.
    @Volatile
    private var waiting: Waiting? = null
    private val live = ConcurrentHashMap.newKeySet<String>()

    fun waitingFor(machine: String): Share? = waiting?.takeIf { it.machine == machine }?.share

    fun give(share: Share, machine: String) {
        waiting?.share?.takeIf { it !== share }?.let(::drop)
        waiting = Waiting(machine, share)
    }

    fun taken(id: String) {
        waiting?.share?.takeIf { it.id == id }?.let(::drop)
    }

    fun drop(share: Share) {
        if (waiting?.share === share) waiting = null
        live.remove(share.id)
        File(root, share.id).deleteRecursively()
    }

    /** The file at `id/position`, only of the share that waits. */
    fun open(path: String): InputStream? {
        val share = waiting?.share ?: return null
        val at = position(path, share.id, share.files.size) ?: return null
        return try {
            File(File(root, share.id), at.toString()).inputStream()
        } catch (_: IOException) {
            null
        }
    }

    suspend fun read(intent: Intent, resolver: ContentResolver, limits: ShareLimits): Share =
        withContext(Dispatchers.IO) {
            // What a process that was killed left behind.
            root.listFiles()?.filter { it.name !in live }?.forEach { it.deleteRecursively() }
            val id = UUID.randomUUID().toString()
            live.add(id)
            val folder = File(root, id)
            var isWhole = false
            try {
                if (!folder.mkdirs()) throw Trouble(R.string.no_room_for_folder)
                copy(id, folder, intent, resolver, limits).also { isWhole = true }
            } finally {
                if (!isWhole) {
                    live.remove(id)
                    folder.deleteRecursively()
                }
            }
        }

    private suspend fun copy(
        id: String,
        folder: File,
        intent: Intent,
        resolver: ContentResolver,
        limits: ShareLimits,
    ): Share {
        val uris = intent.sharedFiles()
        val most = limits.files.toInt()
        val files = mutableListOf<SharedFile>()
        val left = mutableListOf<LeftOut>()
        for (uri in uris.take(most)) {
            coroutineContext.ensureActive()
            val type = resolver.typeOf(uri) ?: intent.type.orEmpty()
            val name = resolver.nameOf(uri) ?: "shared-file"
            val target = File(folder, files.size.toString())
            when (copyTo(target, limits.bytes.toLong()) { resolver.openInputStream(uri) }) {
                Copied.WHOLE -> files.add(SharedFile(name, type.takeIf { '*' !in it }.orEmpty()))
                Copied.TOO_LARGE -> left.add(LeftOut.TooLarge(name))
                Copied.FAILED -> left.add(LeftOut.Unreadable(name))
            }
        }
        if (uris.size > most) left.add(LeftOut.TooMany(uris.size - most))
        return Share(id, sharedText(intent.words(Intent.EXTRA_SUBJECT), intent.words(Intent.EXTRA_TEXT)), files, left)
    }
}

internal enum class Copied { WHOLE, TOO_LARGE, FAILED }

/** Copies a file of another app, which may lie about its size or fail in any way it likes. */
internal suspend fun copyTo(target: File, most: Long, open: () -> InputStream?): Copied {
    val copied = try {
        val input = open() ?: return Copied.FAILED
        input.use { from -> target.outputStream().use { to -> from.copyAtMost(to, most) } }
    } catch (_: IOException) {
        Copied.FAILED
    } catch (_: SecurityException) {
        Copied.FAILED
    } catch (_: IllegalArgumentException) {
        Copied.FAILED
    } catch (_: IllegalStateException) {
        // Also how a coroutine is cancelled, which must not look like a bad file.
        coroutineContext.ensureActive()
        Copied.FAILED
    }
    if (copied != Copied.WHOLE) target.delete()
    return copied
}

private suspend fun InputStream.copyAtMost(to: OutputStream, most: Long): Copied {
    val part = ByteArray(64 * 1024)
    var total = 0L
    while (true) {
        coroutineContext.ensureActive()
        val length = read(part)
        if (length < 0) return Copied.WHOLE
        total += length
        if (total > most) return Copied.TOO_LARGE
        to.write(part, 0, length)
    }
}

/** A title often comes with a link, and is sometimes the start of the text already. */
internal fun sharedText(subject: String, text: String): String = when {
    subject.isBlank() || text.startsWith(subject) -> text
    text.isBlank() -> subject
    else -> "$subject\n$text"
}

internal fun position(path: String, id: String, files: Int): Int? {
    if (!path.startsWith("$id/")) return null
    return path.removePrefix("$id/").toIntOrNull()?.takeIf { it in 0 until files }
}

private fun Intent.words(extra: String) = getCharSequenceExtra(extra)?.toString().orEmpty()

private fun Intent.sharedFiles(): List<Uri> {
    val several = action == Intent.ACTION_SEND_MULTIPLE
    val named = if (several) {
        IntentCompat.getParcelableArrayListExtra(this, Intent.EXTRA_STREAM, Uri::class.java)
    } else {
        IntentCompat.getParcelableExtra(this, Intent.EXTRA_STREAM, Uri::class.java)?.let(::listOf)
    }
    val all = named ?: clipData?.let { clip -> List(clip.itemCount) { clip.getItemAt(it).uri } }
    // With a path, another app could name a file that only this app may read.
    return all.orEmpty().filterNotNull().filter { it.scheme == ContentResolver.SCHEME_CONTENT }.distinct()
}

private fun ContentResolver.typeOf(uri: Uri): String? = try {
    getType(uri)
} catch (_: RuntimeException) {
    // Whatever the other app throws arrives here.
    null
}

private fun ContentResolver.nameOf(uri: Uri): String? = try {
    query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { row ->
        if (row.moveToFirst() && row.columnCount > 0) row.getString(0) else null
    }?.filterNot(Char::isISOControl)?.trim()?.takeLast(200)?.ifEmpty { null }
} catch (_: RuntimeException) {
    null
}
