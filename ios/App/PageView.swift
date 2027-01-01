import UIKit
import WebKit

/// What the page asks of the screen around it.
@MainActor
protocol PageHost: AnyObject {
    func heard(_ message: Message)
    func openOutside(_ url: URL)
    /// The address of the page, which it changes itself.
    func moved(_ url: URL)
    /// iOS ended the page to free memory, or it crashed.
    func gone()
}

/// The web client, which reaches nothing but this app.
@MainActor
final class PageView: NSObject {
    let web: WKWebView
    private weak var host: PageHost?
    private let answer: (URL, String) -> PageAnswer

    /// Messages for the page, in order. One batch is under way at a time.
    private var waiting: [Message] = []
    private var isSending = false
    private var address: NSKeyValueObservation?

    init(host: PageHost, answer: @escaping (URL, String) -> PageAnswer) {
        self.host = host
        self.answer = answer
        let setup = WKWebViewConfiguration()
        let own = Weak()
        setup.setURLSchemeHandler(own, forURLScheme: PageAddress.scheme)
        setup.userContentController.add(own, name: Bridge.handler)
        setup.userContentController.addUserScript(
            WKUserScript(source: Bridge.script, injectionTime: .atDocumentStart, forMainFrameOnly: true)
        )
        setup.allowsInlineMediaPlayback = true
        setup.mediaTypesRequiringUserActionForPlayback = []
        // Numbers in what an agent says are no phone numbers.
        setup.dataDetectorTypes = []
        setup.preferences.javaScriptCanOpenWindowsAutomatically = true
        web = WKWebView(frame: .zero, configuration: setup)
        super.init()
        own.page = self
        web.navigationDelegate = self
        web.uiDelegate = self
        web.isOpaque = false
        web.backgroundColor = Look.page
        web.scrollView.backgroundColor = Look.page
        // The page draws under the bars, and knows where they are.
        web.scrollView.contentInsetAdjustmentBehavior = .never
        web.scrollView.bounces = false
        web.allowsLinkPreview = false
        #if DEBUG
        web.isInspectable = true
        #endif
        address = web.observe(\.url) { [weak self] web, _ in
            MainActor.assumeIsolated {
                if let url = web.url, PageAddress.isPage(url) { self?.host?.moved(url) }
            }
        }
    }

    func load(_ url: URL) {
        waiting = []
        web.load(URLRequest(url: url))
    }

    func post(_ message: Message) {
        waiting.append(message)
        send()
    }

    private func send() {
        guard !isSending, !waiting.isEmpty else { return }
        isSending = true
        let batch = waiting.map(\.body)
        waiting = []
        web.callAsyncJavaScript(Bridge.hear, arguments: ["batch": batch], in: nil, in: .page) { [weak self] _ in
            // A page that is gone hears nothing. The next one asks again.
            self?.isSending = false
            self?.send()
        }
    }

    fileprivate func received(_ message: WKScriptMessage) {
        // Only the page itself is listened to, and nothing that it may show.
        let origin = message.frameInfo.securityOrigin
        guard message.frameInfo.isMainFrame, origin.protocol == PageAddress.scheme, origin.host == PageAddress.host,
              let message = Message(message.body)
        else { return }
        host?.heard(message)
    }

    fileprivate func serve(_ task: WKURLSchemeTask) {
        guard let url = task.request.url else { return task.didFailWithError(URLError(.badURL)) }
        let answer = answer(url, task.request.httpMethod ?? "GET")
        var headers = answer.headers
        headers["Content-Type"] = answer.type
        headers["Content-Length"] = String(answer.body.count)
        headers["X-Content-Type-Options"] = "nosniff"
        guard let response = HTTPURLResponse(
            url: url, statusCode: answer.status, httpVersion: "HTTP/1.1", headerFields: headers
        ) else { return task.didFailWithError(URLError(.badServerResponse)) }
        // All at once, so that the web view cannot stop the task in between.
        task.didReceive(response)
        task.didReceive(answer.body)
        task.didFinish()
    }
}

/// The configuration holds on to its handlers, and would keep the page alive with itself.
private final class Weak: NSObject, WKURLSchemeHandler, WKScriptMessageHandler {
    weak var page: PageView?

    func webView(_ webView: WKWebView, start task: WKURLSchemeTask) { page?.serve(task) }

    func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {}

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        page?.received(message)
    }
}

extension PageView: WKNavigationDelegate, WKUIDelegate {
    func webView(
        _ webView: WKWebView,
        decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
    ) {
        guard let url = action.request.url else { return decisionHandler(.cancel) }
        if PageAddress.isPage(url) { return decisionHandler(.allow) }
        decisionHandler(.cancel)
        // Without a frame it is for a new window.
        if action.targetFrame?.isMainFrame != false { host?.openOutside(url) }
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        isSending = false
        host?.gone()
    }

    func webView(
        _ webView: WKWebView,
        createWebViewWith configuration: WKWebViewConfiguration,
        for action: WKNavigationAction,
        windowFeatures: WKWindowFeatures
    ) -> WKWebView? {
        // The policy above has let it through, so it is a screen of the page.
        if let url = action.request.url, PageAddress.isPage(url) { webView.load(URLRequest(url: url)) }
        return nil
    }

    /// Only the page gets the microphone, to dictate a message, and only that. iOS has asked the
    /// user by then.
    func webView(
        _ webView: WKWebView,
        requestMediaCapturePermissionFor origin: WKSecurityOrigin,
        initiatedByFrame frame: WKFrameInfo,
        type: WKMediaCaptureType,
        decisionHandler: @escaping @MainActor (WKPermissionDecision) -> Void
    ) {
        let isPage = origin.protocol == PageAddress.scheme && origin.host == PageAddress.host
        decisionHandler(isPage && frame.isMainFrame && type == .microphone ? .grant : .deny)
    }
}
