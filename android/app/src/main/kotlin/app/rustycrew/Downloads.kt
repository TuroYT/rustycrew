package app.rustycrew

import android.content.ContentValues
import android.content.Context
import android.provider.MediaStore.Downloads
import android.webkit.MimeTypeMap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.IOException
import java.nio.ByteBuffer

/** First byte of the page's message with a file to keep. See `crates/web/src/phone/frames.rs`. */
const val SAVE: Byte = 8

/** A file as the page sends it: the length of its name, its name, its bytes. */
class PageFile private constructor(val name: String, val message: ByteArray, val start: Int) {
    companion object {
        fun read(message: ByteArray): PageFile? {
            if (message.size < 5) return null
            val length = ByteBuffer.wrap(message, 1, 4).int
            if (length < 0 || length > message.size - 5) return null
            val name = String(message, 5, length).trim().ifEmpty { "file" }
            return PageFile(name, message, 5 + length)
        }
    }
}

/** Puts a file among the phone's downloads. Android chooses another name if this one is taken. */
suspend fun Context.keep(file: PageFile) = withContext(Dispatchers.IO) {
    val extension = file.name.substringAfterLast('.', "").lowercase()
    val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension)
    val about = ContentValues().apply {
        put(Downloads.DISPLAY_NAME, file.name)
        put(Downloads.MIME_TYPE, type ?: "application/octet-stream")
        put(Downloads.IS_PENDING, 1)
    }
    val place = contentResolver.insert(Downloads.EXTERNAL_CONTENT_URI, about)
        ?: throw IOException("Android gave no place for it")
    try {
        val stream = contentResolver.openOutputStream(place) ?: throw IOException("no access")
        stream.use { it.write(file.message, file.start, file.message.size - file.start) }
        val done = ContentValues().apply { put(Downloads.IS_PENDING, 0) }
        contentResolver.update(place, done, null, null)
    } catch (error: IOException) {
        contentResolver.delete(place, null, null)
        throw error
    }
}
