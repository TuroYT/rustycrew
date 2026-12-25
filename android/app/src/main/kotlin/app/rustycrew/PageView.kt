package app.rustycrew

import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.view.ViewGroup.LayoutParams
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.webkit.RenderProcessGoneDetail
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature

/** The name that `crates/web/src/phone/mod.rs` looks for. */
private const val OBJECT = "rustycrewShell"

/** What the page asks of the screen around it. */
interface PageHost {
    fun onText(text: String, page: JavaScriptReplyProxy)
    fun onBytes(bytes: ByteArray)
    fun openOutside(url: Uri)
    fun chooseFiles(intent: Intent, chosen: ValueCallback<Array<Uri>>)
    fun onMoved(url: String)
    fun onLoaded()

    /** Android ended the page to free memory, or it crashed. */
    fun onGone()
}

fun canShowPage(): Boolean =
    WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER) &&
        WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_ARRAY_BUFFER)

/** The web client, which reaches nothing but this app. Needs [canShowPage]. */
@SuppressLint("SetJavaScriptEnabled", "RequiresFeature")
fun pageView(context: Context, assets: PageAssets, host: PageHost): WebView {
    val view = WebView(context)
    view.layoutParams = LayoutParams(MATCH_PARENT, MATCH_PARENT)
    view.setBackgroundColor(context.getColor(R.color.background))
    view.settings.apply {
        javaScriptEnabled = true
        domStorageEnabled = true
        allowFileAccess = false
        allowContentAccess = false
    }
    view.webViewClient = Client(assets, host)
    view.webChromeClient = Files(host)
    // Only our own page gets the object, and only its main frame is listened to.
    WebViewCompat.addWebMessageListener(view, OBJECT, setOf(PAGE)) { _, message, _, isMain, page ->
        if (!isMain) return@addWebMessageListener
        when (message.type) {
            WebMessageCompat.TYPE_ARRAY_BUFFER -> host.onBytes(message.arrayBuffer)
            else -> message.data?.let { host.onText(it, page) }
        }
    }
    return view
}

private class Client(private val assets: PageAssets, private val host: PageHost) : WebViewClient() {
    override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest) =
        assets.answer(request)

    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
        if (isPage(request.url)) return false
        if (request.isForMainFrame) host.openOutside(request.url)
        return true
    }

    override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) =
        host.onMoved(url)

    override fun onPageFinished(view: WebView, url: String) = host.onLoaded()

    override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
        host.onGone()
        return true
    }
}

private class Files(private val host: PageHost) : WebChromeClient() {
    override fun onShowFileChooser(
        view: WebView,
        chosen: ValueCallback<Array<Uri>>,
        params: FileChooserParams,
    ): Boolean {
        val several = params.mode == FileChooserParams.MODE_OPEN_MULTIPLE
        val intent = params.createIntent().putExtra(Intent.EXTRA_ALLOW_MULTIPLE, several)
        host.chooseFiles(intent, chosen)
        return true
    }
}
