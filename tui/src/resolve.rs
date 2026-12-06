//! URL-bar input resolution. Mirrors `InputResolver` in the app; the app's
//! version is authoritative, this one drives the mock engine.

/// The search engines that can be picked by name: the name, what it is
/// called, and the address of a search with `%s` where the words go. The app
/// has the same list (`SearchEngine.all`).
pub const ENGINES: &[(&str, &str, &str)] = &[
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q=%s"),
    ("google", "Google", "https://www.google.com/search?q=%s"),
    ("bing", "Bing", "https://www.bing.com/search?q=%s"),
    ("brave", "Brave Search", "https://search.brave.com/search?q=%s"),
    ("startpage", "Startpage", "https://www.startpage.com/sp/search?query=%s"),
    ("ecosia", "Ecosia", "https://www.ecosia.org/search?q=%s"),
    ("kagi", "Kagi", "https://kagi.com/search?q=%s"),
];
pub const DEFAULT_ENGINE: &str = "duckduckgo";

/// The address of a search for an engine as `settings.json` has it: one of
/// the names, or an address with `%s` in it.
pub fn engine_template(setting: &str) -> Option<&str> {
    let setting = setting.trim();
    if let Some((_, _, template)) = ENGINES.iter().find(|(name, _, _)| name.eq_ignore_ascii_case(setting)) {
        return Some(template);
    }
    let lower = setting.to_lowercase();
    ((lower.starts_with("https://") || lower.starts_with("http://")) && setting.contains("%s")).then_some(setting)
}

/// What an engine is called: its title, or the site of an address.
pub fn engine_title(setting: &str) -> String {
    match ENGINES.iter().find(|(name, _, _)| name.eq_ignore_ascii_case(setting.trim())) {
        Some((_, title, _)) => title.to_string(),
        None => display_host(setting),
    }
}

/// What was typed is searched for, not gone to.
pub fn is_search(raw: &str) -> bool {
    let input = raw.trim();
    !input.is_empty() && !has_scheme(input) && !looks_like_host(input)
}

/// `engine` is the search engine as `settings.json` has it.
pub fn resolve(raw: &str, engine: &str) -> Option<String> {
    let input = raw.trim();
    if input.is_empty() {
        return None;
    }
    if has_scheme(input) {
        return Some(input.to_string());
    }
    if looks_like_host(input) {
        return Some(format!("https://{input}"));
    }
    Some(search_url(input, engine_template(engine).unwrap_or(ENGINES[0].2)))
}

fn has_scheme(s: &str) -> bool {
    let lower = s.to_lowercase();
    // These carry a payload, not an address, so spaces are legitimate.
    if lower.starts_with("data:") || lower.starts_with("javascript:") {
        return true;
    }
    if s.contains(' ') {
        return false;
    }
    for prefix in ["about:", "file:", "blob:", "mailto:"] {
        if lower.starts_with(prefix) {
            return true;
        }
    }
    let Some(pos) = s.find("://") else { return false };
    let scheme = &s[..pos];
    let mut chars = scheme.chars();
    match chars.next() {
        Some(c) if c.is_alphabetic() => {}
        _ => return false,
    }
    scheme.chars().all(|c| c.is_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn looks_like_host(s: &str) -> bool {
    if s.contains(' ') {
        return false;
    }
    let authority = s.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }
    if authority.starts_with('[') {
        return authority.contains(']');
    }
    let mut host = authority;
    if let Some(colon) = host.rfind(':') {
        let port = &host[colon + 1..];
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        host = &host[..colon];
    }
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return false;
    }
    host.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '.')
}

fn search_url(query: &str, template: &str) -> String {
    let mut out = String::new();
    for byte in query.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    template.replacen("%s", &out, 1)
}

/// Short label for a URL when a tab has no title yet.
pub fn display_host(url: &str) -> String {
    // A data: URL has no host, and its payload makes a useless label.
    if url.len() >= 5 && url[..5].eq_ignore_ascii_case("data:") {
        return "data: page".to_string();
    }
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> Option<String> {
        resolve(s, DEFAULT_ENGINE)
    }

    #[test]
    fn scheme_is_kept() {
        assert_eq!(r("https://example.com/a?b=1").as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(r("http://localhost:3000").as_deref(), Some("http://localhost:3000"));
        assert_eq!(r("about:blank").as_deref(), Some("about:blank"));
        assert_eq!(r("file:///tmp/x.html").as_deref(), Some("file:///tmp/x.html"));
        assert_eq!(r("data:text/html,<b>a b</b>").as_deref(), Some("data:text/html,<b>a b</b>"));
        assert_eq!(r("about: blank").as_deref(), Some("https://duckduckgo.com/?q=about%3A%20blank"));
    }

    #[test]
    fn hosts_get_https() {
        assert_eq!(r("example.com").as_deref(), Some("https://example.com"));
        assert_eq!(r("  example.com/path?q=1 ").as_deref(), Some("https://example.com/path?q=1"));
        assert_eq!(r("localhost").as_deref(), Some("https://localhost"));
        assert_eq!(r("localhost:8080/x").as_deref(), Some("https://localhost:8080/x"));
        assert_eq!(r("192.168.1.1").as_deref(), Some("https://192.168.1.1"));
        assert_eq!(r("sub.domain.co.uk").as_deref(), Some("https://sub.domain.co.uk"));
    }

    #[test]
    fn everything_else_searches() {
        assert_eq!(r("swift concurrency").as_deref(), Some("https://duckduckgo.com/?q=swift%20concurrency"));
        assert_eq!(r("webkit").as_deref(), Some("https://duckduckgo.com/?q=webkit"));
        assert_eq!(r("what is a.b c").as_deref(), Some("https://duckduckgo.com/?q=what%20is%20a.b%20c"));
        assert_eq!(r("foo:bar").as_deref(), Some("https://duckduckgo.com/?q=foo%3Abar"));
        assert_eq!(r("a&b=c").as_deref(), Some("https://duckduckgo.com/?q=a%26b%3Dc"));
        assert_eq!(r("example.").as_deref(), Some("https://duckduckgo.com/?q=example."));
    }

    #[test]
    fn empty_is_none() {
        assert_eq!(r(""), None);
        assert_eq!(r("   "), None);
    }

    #[test]
    fn host_labels() {
        assert_eq!(display_host("https://www.example.com/a/b"), "example.com");
        assert_eq!(display_host("about:blank"), "about:blank");
        assert_eq!(display_host("data:text/html,<b>x</b>"), "data: page");
    }

    #[test]
    fn a_search_goes_to_the_engine_that_was_chosen() {
        assert_eq!(resolve("swift concurrency", "google").as_deref(), Some("https://www.google.com/search?q=swift%20concurrency"));
        assert_eq!(resolve("a&b", "startpage").as_deref(), Some("https://www.startpage.com/sp/search?query=a%26b"));
        assert_eq!(resolve("cats", "https://search.example/find?q=%s&lang=en").as_deref(), Some("https://search.example/find?q=cats&lang=en"));
        // An address is an address whatever the engine.
        assert_eq!(resolve("example.com", "google").as_deref(), Some("https://example.com"));
        // Nonsense in the settings is the engine there always was.
        assert_eq!(resolve("cats", "nonsense").as_deref(), Some("https://duckduckgo.com/?q=cats"));
        assert_eq!(resolve("cats", "ftp://x/%s").as_deref(), Some("https://duckduckgo.com/?q=cats"));
        assert_eq!(engine_title("brave"), "Brave Search");
        assert_eq!(engine_title("https://search.example/find?q=%s"), "search.example");
        assert!(is_search("what is a.b c") && !is_search("example.com") && !is_search("about:blank") && !is_search(" "));
    }
}
