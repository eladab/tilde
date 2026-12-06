import Foundation
import TildeCore

/// The few choices that are made by editing a file: `settings.json`, beside
/// the session. Every key is optional. The TUI reads the same file for the
/// keys that are its own (`discard_after_minutes`). The search engine is the
/// one choice that is also made from the app, which then writes it here.
struct Settings {
    /// `content_blocking`: block requests to advertising and tracking networks.
    var contentBlocking = true
    /// `blocklist_url`: a list of domains to block, one per line or as a
    /// hosts file, fetched once a week. An empty string fetches nothing.
    var blocklistURL = URL(string: "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=nohtml&showintro=0&mimetype=plaintext")
    /// `search_engine`: one of the names in `SearchEngine.all`, or the address
    /// of a search with `%s` where the words go.
    var searchEngine = SearchEngine.standard

    static func load(from directory: URL) -> Settings {
        var settings = Settings()
        guard let data = try? Data(contentsOf: directory.appendingPathComponent("settings.json")),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return settings }
        if let value = object["content_blocking"] as? Bool { settings.contentBlocking = value }
        if let value = object["blocklist_url"] as? String {
            let url = URL(string: value)
            settings.blocklistURL = url?.scheme == "https" ? url : nil
        }
        if let value = object["search_engine"] as? String, let engine = SearchEngine.named(value) {
            settings.searchEngine = engine
        }
        return settings
    }

    /// Writes one key, leaving the rest of the file as it is. A file that is
    /// there but cannot be read as JSON is not written over.
    @discardableResult
    static func write(_ key: String, _ value: Any, in directory: URL) -> Bool {
        let file = directory.appendingPathComponent("settings.json")
        var object: [String: Any] = [:]
        if let data = try? Data(contentsOf: file) {
            guard let read = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return false }
            object = read
        }
        object[key] = value
        guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]) else { return false }
        return (try? data.write(to: file, options: .atomic)) != nil
    }
}
