import Foundation

/// Where what is typed is searched for when it is not an address.
public struct SearchEngine: Equatable, Sendable {
    /// What `settings.json` and the commands call it; empty for an address
    /// of the user's own.
    public let name: String
    public let title: String
    /// The address of a search, with `%s` where the words go.
    public let template: String

    /// The engines that can be picked by name. The TUI has the same list
    /// (`ENGINES` in `resolve.rs`).
    public static let all: [SearchEngine] = [
        SearchEngine(name: "duckduckgo", title: "DuckDuckGo", template: "https://duckduckgo.com/?q=%s"),
        SearchEngine(name: "google", title: "Google", template: "https://www.google.com/search?q=%s"),
        SearchEngine(name: "bing", title: "Bing", template: "https://www.bing.com/search?q=%s"),
        SearchEngine(name: "brave", title: "Brave Search", template: "https://search.brave.com/search?q=%s"),
        SearchEngine(name: "startpage", title: "Startpage", template: "https://www.startpage.com/sp/search?query=%s"),
        SearchEngine(name: "ecosia", title: "Ecosia", template: "https://www.ecosia.org/search?q=%s"),
        SearchEngine(name: "kagi", title: "Kagi", template: "https://kagi.com/search?q=%s"),
    ]
    public static let standard = all[0]

    /// An engine from what `settings.json` says: one of the names, or an
    /// address with `%s` in it.
    public static func named(_ setting: String) -> SearchEngine? {
        let setting = setting.trimmingCharacters(in: .whitespacesAndNewlines)
        if let known = all.first(where: { $0.name == setting.lowercased() }) { return known }
        let lower = setting.lowercased()
        guard lower.hasPrefix("https://") || lower.hasPrefix("http://"), setting.contains("%s"),
              URL(string: setting.replacingOccurrences(of: "%s", with: "x")) != nil else { return nil }
        return SearchEngine(name: "", title: setting, template: setting)
    }

    /// What is written to `settings.json` for this engine.
    public var setting: String { name.isEmpty ? template : name }
}

/// Turns raw URL-bar text into a URL: explicit scheme, bare host, or search.
public enum InputResolver {
    public static func resolve(_ raw: String, search: SearchEngine = .standard) -> URL? {
        let input = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if input.isEmpty { return nil }
        if hasScheme(input), let url = URL(string: input) { return url }
        if looksLikeHost(input), let url = URL(string: "https://" + input) { return url }
        return searchURL(input, engine: search)
    }

    static func hasScheme(_ s: String) -> Bool {
        let lower = s.lowercased()
        // These carry a payload, not an address, so spaces are legitimate.
        for prefix in ["data:", "javascript:"] where lower.hasPrefix(prefix) {
            return true
        }
        if s.contains(" ") { return false }
        for prefix in ["about:", "file:", "blob:", "mailto:"] where lower.hasPrefix(prefix) {
            return true
        }
        guard let range = s.range(of: "://") else { return false }
        let scheme = s[s.startIndex..<range.lowerBound]
        guard let first = scheme.first, first.isLetter else { return false }
        return scheme.allSatisfy { $0.isLetter || $0.isNumber || $0 == "+" || $0 == "-" || $0 == "." }
    }

    static func looksLikeHost(_ s: String) -> Bool {
        if s.contains(" ") { return false }
        // Split off path/query/fragment, then an optional port.
        let authority = s.split(whereSeparator: { $0 == "/" || $0 == "?" || $0 == "#" }).first.map(String.init) ?? ""
        if authority.isEmpty { return false }
        var host = authority
        if host.hasPrefix("[") { return host.contains("]") } // IPv6 literal
        if let colon = host.lastIndex(of: ":") {
            let port = host[host.index(after: colon)...]
            guard !port.isEmpty, port.allSatisfy({ $0.isNumber }) else { return false }
            host = String(host[..<colon])
        }
        if host.lowercased() == "localhost" { return true }
        let labels = host.split(separator: ".", omittingEmptySubsequences: false)
        guard labels.count >= 2, labels.allSatisfy({ !$0.isEmpty }) else { return false }
        return host.allSatisfy { $0.isLetter || $0.isNumber || $0 == "-" || $0 == "." }
    }

    static func searchURL(_ query: String, engine: SearchEngine = .standard) -> URL? {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        let encoded = query.addingPercentEncoding(withAllowedCharacters: allowed) ?? ""
        return URL(string: engine.template.replacingOccurrences(of: "%s", with: encoded))
    }
}
