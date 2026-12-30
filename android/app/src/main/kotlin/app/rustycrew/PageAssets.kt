package app.rustycrew

import android.content.res.AssetManager
import android.net.Uri
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import java.util.Base64

private const val PAGE_HOST = "appassets.androidplatform.net"

/** The page's origin. Nothing is asked of the network for it. */
const val PAGE = "https://$PAGE_HOST"

fun isPage(url: Uri): Boolean = url.scheme == "https" && url.host == PAGE_HOST

/**
 * The web client that the app carries, with the headers that its own server gives it.
 * [machine] is the key of the one to show, asked at each load.
 */
class PageAssets(
    private val assets: AssetManager,
    private val shares: Shares,
    private val machine: () -> String,
) {
    private val html by lazy { assets.open("web/index.html").use(InputStream::readBytes) }
    private val policy by lazy { contentPolicy(String(html)) }

    /** Every request of the page ends here. `null` only for what the page itself holds. */
    fun answer(request: WebResourceRequest): WebResourceResponse? {
        val url = request.url
        if (url.scheme == "data" || url.scheme == "blob") return null
        if (!isPage(url) || request.method != "GET") return refusal(403, "Forbidden")
        val name = url.path.orEmpty().trimStart('/')
        if (name.startsWith(SHARED)) {
            val file = shares.open(name.removePrefix(SHARED)) ?: return refusal(404, "Not Found")
            return answer("application/octet-stream", file, mapOf("Cache-Control" to "no-store"))
        }
        if (name.isNotEmpty() && name != "index.html") {
            open(name)?.let { return answer(contentType(name), it) }
            // The client owns every other address, except those that look like a missing file.
            if ('.' in name.substringAfterLast('/')) return refusal(404, "Not Found")
        }
        val headers = mapOf("Content-Security-Policy" to policy, "Cache-Control" to "no-cache")
        val page = pageOf(machine(), String(html)).toByteArray()
        return answer("text/html", ByteArrayInputStream(page), headers)
    }

    private fun open(name: String): InputStream? = try {
        assets.open("web/$name")
    } catch (_: IOException) {
        null
    }

    private fun answer(type: String, body: InputStream, headers: Map<String, String> = mapOf()) =
        WebResourceResponse(type, "utf-8", 200, "OK", headers, body)

    private fun refusal(status: Int, reason: String) =
        WebResourceResponse("text/plain", "utf-8", status, reason, mapOf(), ByteArrayInputStream(ByteArray(0)))
}

/**
 * Tells the page whose it is before it reads what it kept: every machine has the same origin.
 * The key is hexadecimal, and anything else is left out.
 */
internal fun pageOf(machine: String, html: String): String {
    val key = machine.filter { it in '0'..'9' || it in 'a'..'f' }
    return html.replaceFirst("<head>", "<head><meta name=\"rustycrew-machine\" content=\"$key\" />")
}

internal fun contentType(name: String): String = when (name.substringAfterLast('.')) {
    "js" -> "text/javascript"
    "wasm" -> "application/wasm"
    "css" -> "text/css"
    "json" -> "application/json"
    "woff2" -> "font/woff2"
    "svg" -> "image/svg+xml"
    "png" -> "image/png"
    else -> "application/octet-stream"
}

private val INLINE_SCRIPT =
    Regex("<script(?![^>]*\\ssrc[\\s=])[^>]*>(.*?)</script", RegexOption.DOT_MATCHES_ALL)

/** The one of `crates/assets`: the page runs its own scripts, and nothing else. */
internal fun contentPolicy(html: String): String {
    val scripts = INLINE_SCRIPT.findAll(html).joinToString("") { found ->
        val hash = MessageDigest.getInstance("SHA-256").digest(found.groupValues[1].toByteArray())
        " 'sha256-${Base64.getEncoder().encodeToString(hash)}'"
    }
    return "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'$scripts; " +
        "style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; font-src 'self'; " +
        "connect-src 'self'; manifest-src 'self'; worker-src 'self'; " +
        "base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
}
