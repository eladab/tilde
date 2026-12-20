//! Routing: addresses that belong to a space open in it.
//!
//! A space has a list of sites. An address opened from outside a page (a
//! link clicked in another app, an address typed into a new tab, a line of
//! the palette) that falls under one of them opens in that space, and so in
//! its profile, whichever space is showing.
//!
//! A site is written as a host, optionally followed by the start of a path:
//! `github.com`, `github.com/acme`, `localhost:3000`. A host stands for its
//! subdomains too. When the sites of several spaces fit an address, the
//! longest host wins, and then the longest path.

use crate::app::App;
use crate::resolve::display_host;

/// The most a space's list of sites may hold, as typed.
pub const SITES_LIMIT: usize = 400;

/// A site as it is kept: lower-case host, no scheme, no `www.`, no `*.`,
/// then the path without its last slash. `None` when there is no host in it.
pub fn normalize(pattern: &str) -> Option<String> {
    let text = pattern.trim();
    let text = text.split_once("://").map_or(text, |(_, rest)| rest);
    let text = text.split(['?', '#']).next().unwrap_or(text);
    let (host, path) = match text.find('/') {
        Some(at) => (&text[..at], &text[at..]),
        None => (text, ""),
    };
    let host = host.to_lowercase();
    let host = host.trim_start_matches("*.").trim_start_matches("www.").trim_matches('.');
    if host.is_empty() || host.contains('*') {
        return None;
    }
    let path = path.trim_end_matches('*').trim_end_matches('/');
    Some(format!("{host}{path}"))
}

/// The sites in a typed list: separated by commas or spaces, each one once.
pub fn parse_list(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for site in text.split([',', ' ', '\n', '\t']).filter_map(normalize) {
        if !out.contains(&site) {
            out.push(site);
        }
    }
    out
}

/// Host (with its port, if it has one) and path of an address.
fn host_and_path(url: &str) -> Option<(String, &str)> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (host, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    // A name and password before the host are not part of it.
    let host = host.rsplit('@').next().unwrap_or(host).to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    (!host.is_empty()).then_some((host, path))
}

/// How closely a site fits an address: the lengths of the host and of the
/// path that matched, or `None` when it does not fit.
pub fn fit(site: &str, url: &str) -> Option<(usize, usize)> {
    let (host, path) = host_and_path(url)?;
    let (site_host, site_path) = match site.find('/') {
        Some(at) => (&site[..at], &site[at..]),
        None => (site, ""),
    };
    // A site that names no port stands for every port.
    let host = if site_host.contains(':') { host.as_str() } else { host.split(':').next().unwrap_or(&host) };
    let host_fits = host == site_host || host.strip_suffix(site_host).is_some_and(|before| before.ends_with('.'));
    // A path fits whole segments: `/acme` is not the start of `/acme-corp`.
    let path_fits = site_path.is_empty() || path.strip_prefix(site_path).is_some_and(|after| after.is_empty() || after.starts_with('/'));
    (host_fits && path_fits).then_some((site_host.len(), site_path.len()))
}

impl App {
    /// The space an address belongs to and the site that says so, if any
    /// space claims it. Between equals the space that is showing wins.
    pub fn route_for(&self, url: &str) -> Option<(usize, String)> {
        let mut best: Option<((usize, usize, bool), usize, &String)> = None;
        for (index, space) in self.spaces.iter().enumerate() {
            for site in &space.routes {
                let Some((host, path)) = fit(site, url) else { continue };
                let rank = (host, path, index == self.space);
                if best.as_ref().is_none_or(|(held, _, _)| rank > *held) {
                    best = Some((rank, index, site));
                }
            }
        }
        best.map(|(_, index, site)| (index, site.clone()))
    }

    /// Opens an address in a new tab of the space it belongs to: the one
    /// whose sites it falls under, or failing that the one showing.
    pub(crate) fn open_routed(&mut self, url: String, title: String) {
        let route = self.route_for(&url).filter(|(space, _)| *space != self.space);
        if let Some((space, _)) = &route {
            self.cancel_edit();
            self.switch_space(*space);
        }
        self.open_in_new_tab(url, title);
        if let Some((space, site)) = route {
            // The page is about to take the keys, which clears what is said.
            let notice = format!("Opened in ~/{}, where {site} goes.", self.spaces[space].name);
            self.message = Some(notice.clone());
            self.page_notice = Some(notice);
        }
    }

    /// Makes the site of the page that is showing one of this space's, or,
    /// when it already is, stops it being one.
    pub fn toggle_route(&mut self) {
        let host = self.current().map(|tab| tab.url.clone()).and_then(|url| host_and_path(&url).map(|_| display_host(&url)));
        let Some(site) = host.as_deref().and_then(normalize) else {
            self.message = Some("There is no site here to send to this space.".into());
            return;
        };
        let name = self.current_space().name.clone();
        let routes = &mut self.spaces[self.space].routes;
        if let Some(at) = routes.iter().position(|held| *held == site) {
            routes.remove(at);
            self.message = Some(format!("{site} no longer opens in ~/{name}."));
        } else {
            routes.push(site.clone());
            // A site goes to one space: another that had it lets it go.
            let here = self.space;
            for (index, space) in self.spaces.iter_mut().enumerate() {
                if index != here {
                    space.routes.retain(|held| *held != site);
                }
            }
            self.message = Some(format!("{site} opens in ~/{name} from now on."));
        }
        self.session_dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_are_normalised() {
        assert_eq!(normalize("https://www.GitHub.com/acme/").as_deref(), Some("github.com/acme"));
        assert_eq!(normalize("*.corp.example").as_deref(), Some("corp.example"));
        assert_eq!(normalize("github.com/acme/*").as_deref(), Some("github.com/acme"));
        assert_eq!(normalize("localhost:3000").as_deref(), Some("localhost:3000"));
        assert_eq!(normalize("  "), None);
        assert_eq!(normalize("*"), None);
        assert_eq!(parse_list("github.com/acme, *.corp.example  github.com/acme"), vec!["github.com/acme", "corp.example"]);
    }

    #[test]
    fn a_host_stands_for_its_subdomains() {
        assert!(fit("example.com", "https://example.com").is_some());
        assert!(fit("example.com", "https://www.example.com/a?b").is_some());
        assert!(fit("example.com", "http://docs.example.com/").is_some());
        assert!(fit("example.com", "https://notexample.com/").is_none());
        assert!(fit("example.com", "https://example.com.evil.test/").is_none());
        assert!(fit("example.com", "about:blank").is_none());
        assert!(fit("example.com", "https://user@example.com:8443/x").is_some());
        assert!(fit("localhost:3000", "http://localhost:3000/x").is_some());
        assert!(fit("localhost:3000", "http://localhost:4000/x").is_none());
    }

    #[test]
    fn a_path_fits_whole_segments() {
        assert!(fit("github.com/acme", "https://github.com/acme").is_some());
        assert!(fit("github.com/acme", "https://github.com/acme/repo/pull/3").is_some());
        assert!(fit("github.com/acme", "https://github.com/acme?tab=repositories").is_some());
        assert!(fit("github.com/acme", "https://github.com/acme-corp").is_none());
        assert!(fit("github.com/acme", "https://github.com/").is_none());
        // The longer host is the closer fit, and then the longer path.
        assert!(fit("docs.example.com", "https://docs.example.com/a") > fit("example.com/a", "https://docs.example.com/a"));
        assert!(fit("github.com/acme", "https://github.com/acme/x") > fit("github.com", "https://github.com/acme/x"));
    }
}
