import Foundation
import WebKit
import TildeCore

/// Asks again for what a page loaded without script, to show its content in
/// the dev tools.
///
/// WebKit hands an app neither the body of a document nor that of a script
/// or a stylesheet, so the only way to show their source is to fetch it once
/// more. That is a second request, made by Tilde and not by the page: it is
/// only ever a GET, it is made when the request's details are opened and not
/// before, and what comes back says that this is where it is from.
///
/// It goes out with the page's user agent, and with the profile's cookies
/// when it is to the page's own site, so that a page behind a login shows
/// what the user sees. Nothing it is answered with is kept: no cookie is
/// stored and nothing is cached.
final class SourceFetcher: NSObject, URLSessionTaskDelegate {
    struct Source {
        var status = 0
        var headers: [[String]] = []
        var mime = ""
        /// The body, when it is text; cut to `NetLog.maxBody`.
        var text: String?
        var truncated = false
        var bytes = 0
        /// Why there is no text, in words for the user.
        var problem: String?
    }

    /// More than this is not made into text: what is shown is cut far shorter anyway.
    private static let maxBytes = 8 * 1024 * 1024

    private lazy var session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.urlCache = nil
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        return URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
    }()

    /// Fetches `url` as the page `page` of `webView` would. `document` says
    /// it is a page or a frame, as opposed to something a page includes.
    /// `done` is called on the main queue.
    func fetch(_ url: URL, document: Bool, for webView: WKWebView, done: @escaping (Source) -> Void) {
        let page = webView.url
        let store = webView.configuration.websiteDataStore.httpCookieStore
        webView.evaluateJavaScript("navigator.userAgent", in: nil, in: .defaultClient) { [weak self] result in
            var agent: String?
            if case .success(let value) = result { agent = value as? String }
            store.getAllCookies { cookies in
                guard let self else { return }
                var request = URLRequest(url: url, timeoutInterval: 20)
                if let agent { request.setValue(agent, forHTTPHeaderField: "User-Agent") }
                request.setValue(document ? "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8" : "*/*",
                                 forHTTPHeaderField: "Accept")
                if !document, let page, let referer = Self.referer(from: page, to: url) {
                    request.setValue(referer, forHTTPHeaderField: "Referer")
                }
                // Cookies go to the page's own site only, as they would from the page.
                if document || Self.sameSite(url, page) {
                    let fitting = Self.cookies(cookies, for: url)
                    if let header = HTTPCookie.requestHeaderFields(with: fitting)["Cookie"], !header.isEmpty {
                        request.setValue(header, forHTTPHeaderField: "Cookie")
                    }
                }
                self.session.dataTask(with: request) { data, response, error in
                    let source = Self.read(data: data, response: response, error: error)
                    DispatchQueue.main.async { done(source) }
                }.resume()
            }
        }
    }

    /// A redirect to another host does not take the cookies along.
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        var next = request
        if request.url?.host?.lowercased() != task.originalRequest?.url?.host?.lowercased() {
            next.setValue(nil, forHTTPHeaderField: "Cookie")
        }
        completionHandler(next)
    }

    // MARK: Parts

    /// What a page says of itself to another address: all of its own address
    /// to its own origin, only the origin to others, nothing from https to http.
    static func referer(from page: URL, to url: URL) -> String? {
        guard let scheme = page.scheme?.lowercased(), ["http", "https"].contains(scheme), let host = page.host else { return nil }
        if scheme == "https" && url.scheme?.lowercased() != "https" { return nil }
        let port = page.port.map { ":\($0)" } ?? ""
        let origin = "\(scheme)://\(host)\(port)"
        let sameOrigin = url.scheme?.lowercased() == scheme && url.host?.lowercased() == host.lowercased() && url.port == page.port
        guard sameOrigin, var parts = URLComponents(url: page, resolvingAgainstBaseURL: false) else { return origin + "/" }
        parts.fragment = nil
        parts.user = nil
        parts.password = nil
        return parts.string ?? origin + "/"
    }

    /// Whether an address is of the page's own site: the same host, or one
    /// a subdomain of the other.
    static func sameSite(_ url: URL, _ page: URL?) -> Bool {
        guard let a = url.host?.lowercased(), let b = page?.host?.lowercased() else { return false }
        return SiteMatch.belongs(a, to: b) || SiteMatch.belongs(b, to: a)
    }

    /// The cookies a request to an address carries.
    static func cookies(_ all: [HTTPCookie], for url: URL) -> [HTTPCookie] {
        guard let host = url.host?.lowercased() else { return [] }
        let path = url.path.isEmpty ? "/" : url.path
        let secure = url.scheme?.lowercased() == "https"
        return all.filter { cookie in
            let domain = cookie.domain.lowercased()
            let hostFits = domain.hasPrefix(".") ? SiteMatch.belongs(host, to: String(domain.dropFirst())) : host == domain
            let base = cookie.path.isEmpty ? "/" : cookie.path
            let pathFits = path == base || path.hasPrefix(base.hasSuffix("/") ? base : base + "/")
            return hostFits && pathFits && (secure || !cookie.isSecure)
        }
    }

    private static func textual(_ mime: String) -> Bool {
        let mime = mime.lowercased()
        if mime.isEmpty || mime.hasPrefix("text/") || mime.hasSuffix("+xml") || mime.hasSuffix("+json") { return true }
        return ["application/javascript", "application/x-javascript", "application/ecmascript", "application/json",
                "application/xml", "application/xhtml+xml", "application/manifest+json"].contains(mime)
    }

    private static func read(data: Data?, response: URLResponse?, error: Error?) -> Source {
        var source = Source()
        if let http = response as? HTTPURLResponse {
            source.status = http.statusCode
            source.headers = http.allHeaderFields.compactMap { key, value in
                guard let key = key as? String else { return nil }
                return [key, "\(value)"]
            }.sorted { $0[0].lowercased() < $1[0].lowercased() }
        }
        source.mime = response?.mimeType ?? ""
        guard let data, error == nil else {
            source.problem = error?.localizedDescription ?? "Nothing came back."
            return source
        }
        source.bytes = data.count
        guard textual(source.mime) else {
            source.problem = "It is not text (\(source.mime), \(data.count) bytes)."
            return source
        }
        let kept = data.prefix(maxBytes)
        var encoding = String.Encoding.utf8
        if let name = response?.textEncodingName {
            let known = CFStringConvertIANACharSetNameToEncoding(name as CFString)
            if known != kCFStringEncodingInvalidId {
                encoding = String.Encoding(rawValue: CFStringConvertEncodingToNSStringEncoding(known))
            }
        }
        // Bytes that are not what the server says they are still show as something.
        let text = String(data: kept, encoding: encoding) ?? String(decoding: kept, as: UTF8.self)
        source.truncated = text.count > NetLog.maxBody || kept.count < data.count
        source.text = text.count > NetLog.maxBody ? String(text.prefix(NetLog.maxBody)) : text
        return source
    }
}
