package app.rustycrew

import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.text.InputType
import android.view.View
import android.view.ViewGroup.LayoutParams
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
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

    /** The page asks for the microphone, to dictate a message. */
    fun useMicrophone(request: PermissionRequest)
    fun onMoved(url: String)
    fun onLoaded()

    /** Android ended the page to free memory, or it crashed. */
    fun onGone()
}

fun canShowPage(): Boolean =
    WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER) &&
        WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_ARRAY_BUFFER)

class PageView(context: Context) : WebView(context) {
    /** What is typed goes to a terminal: suggestions would hold back or change it. */
    var typesPlainly = false
        set(on) {
            if (field == on) return
            field = on
            context.getSystemService(InputMethodManager::class.java).restartInput(this)
        }

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection? {
        val connection = super.onCreateInputConnection(outAttrs) ?: return null
        // The one kind of text that every keyboard types letter by letter.
        if (typesPlainly) {
            outAttrs.inputType = InputType.TYPE_CLASS_TEXT or
                InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or
                InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        }
        return connection
    }
}

/** The web client, which reaches nothing but this app. Needs [canShowPage]. */
@SuppressLint("SetJavaScriptEnabled", "RequiresFeature")
fun pageView(context: Context, assets: PageAssets, host: PageHost): PageView {
    cutOff()
    val view = PageView(context)
    // What is said to an agent is not for the password manager of the phone either.
    view.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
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

/**
 * The page needs no network, but the web view would ask Google about each field that it sees. All it
 * asks for goes to a port of the phone where no app may listen.
 */
@SuppressLint("RequiresFeature")
private fun cutOff() {
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) return
    val nowhere = ProxyConfig.Builder().addProxyRule("http://127.0.0.1:1").removeImplicitRules().build()
    ProxyController.getInstance().setProxyOverride(nowhere, Runnable::run) {}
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
    // Without this the web view refuses. Only our page gets the microphone, and only that.
    override fun onPermissionRequest(request: PermissionRequest) {
        val microphone = PermissionRequest.RESOURCE_AUDIO_CAPTURE
        if (isPage(request.origin) && request.resources.singleOrNull() == microphone) {
            host.useMicrophone(request)
        } else {
            request.deny()
        }
    }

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
