//! Purging: closing the tabs that have piled up in the space that is
//! showing, by three plain rules.
//!
//! - A tab on the same page as another tab of its space is a duplicate: the
//!   one looked at last stays.
//! - A tab nobody has looked at for a week is old (`purge_after_days` in
//!   `settings.json`).
//! - A tab nobody has looked at for two days goes too, when its space has a
//!   tab of the same site that was looked at since.
//!
//! Pinned tabs, tabs that were given a name, the tab that is showing and
//! tabs that are heard or on a call are never closed. The rules are blunt on
//! purpose and will now and then close a tab that was wanted: what is
//! closed is listed first, and can be reopened afterwards.

use crate::app::{App, TabEntry};
use crate::protocol::{Mode, Request};
use crate::resolve::display_host;
use crate::ui::{fit, put, Palette};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use unicode_width::UnicodeWidthStr;

const DAY: u64 = 24 * 3600;
/// After how many days a tab nobody looks at is old, unless `settings.json`
/// says otherwise.
pub const DEFAULT_PURGE_DAYS: u64 = 7;
/// After how long a tab makes way for a newer one of the same site.
const SIMILAR_AFTER: u64 = 2 * DAY;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Another tab of the space is on the same page.
    Duplicate,
    /// Not looked at for `App::purge_after`.
    Stale,
    /// Not looked at for two days, and a tab of the same site has been since.
    Similar,
}

/// A tab a purge would close.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub key: u64,
    pub label: String,
    pub site: String,
    pub why: Why,
    /// For how long the tab has not been looked at, in seconds.
    pub idle: u64,
}

/// After how long a tab is old, in seconds, read from `settings.json` beside
/// the session: `{"purge_after_days": 7}`. Zero means tabs are never old,
/// which leaves a purge only the duplicates.
pub fn purge_after(session: Option<&Path>) -> Option<u64> {
    let days = session
        .and_then(|path| std::fs::read_to_string(path.with_file_name("settings.json")).ok())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value["purge_after_days"].as_u64())
        .unwrap_or(DEFAULT_PURGE_DAYS);
    (days > 0).then(|| days.saturating_mul(DAY))
}

/// What makes two tabs the same page: the address, less its fragment and a
/// last slash.
fn page_of(url: &str) -> &str {
    url.split('#').next().unwrap_or(url).trim_end_matches('/')
}

/// "9 days", "30 hours"
pub fn age(seconds: u64) -> String {
    match seconds {
        s if s >= 2 * DAY => format!("{} days", s / DAY),
        s if s >= 2 * 3600 => format!("{} hours", s / 3600),
        s if s >= 3600 => "1 hour".to_string(),
        _ => "under an hour".to_string(),
    }
}

/// The tabs of one space the rules would close, in the order they are listed.
fn candidates_in(tabs: &[TabEntry], showing: Option<u64>, now: u64, after: Option<u64>) -> Vec<Candidate> {
    // Tabs that are kept whatever their age.
    let held = |tab: &TabEntry| {
        tab.pinned || tab.name.is_some() || tab.audible || tab.camera || tab.microphone || tab.pending || Some(tab.key) == showing
    };
    // Of the tabs on one page the one to keep: a held one, else the one looked at last.
    let rank = |tab: &TabEntry| (held(tab), tab.seen, tab.used);
    let mut keeper: HashMap<&str, usize> = HashMap::new();
    for (index, tab) in tabs.iter().enumerate().filter(|(_, tab)| !tab.url.is_empty()) {
        let best = keeper.entry(page_of(&tab.url)).or_insert(index);
        if rank(tab) > rank(&tabs[*best]) {
            *best = index;
        }
    }
    let mut found = Vec::new();
    for (index, tab) in tabs.iter().enumerate() {
        if tab.url.is_empty() || held(tab) {
            continue;
        }
        // A tab whose time is not known yet counts as looked at just now.
        let idle = if tab.seen == 0 { 0 } else { now.saturating_sub(tab.seen) };
        let site = display_host(&tab.url);
        let newer_of_site = || tabs.iter().any(|other| other.key != tab.key && other.seen > tab.seen && !site.is_empty() && display_host(&other.url) == site);
        let why = if keeper.get(page_of(&tab.url)) != Some(&index) {
            Why::Duplicate
        } else if after.is_some_and(|after| idle >= after) {
            Why::Stale
        } else if after.is_some() && idle >= SIMILAR_AFTER && newer_of_site() {
            Why::Similar
        } else {
            continue;
        };
        found.push(Candidate { key: tab.key, label: tab.label(), site, why, idle });
    }
    found
}

/// Takes the tabs to close out of a space's list, keeping its selection on
/// the tab it was on.
fn take_doomed(tabs: &mut Vec<TabEntry>, selected: &mut usize, doomed: &HashSet<u64>) -> Vec<TabEntry> {
    let stays_on = tabs.get(*selected).map(|tab| tab.key);
    let (gone, kept): (Vec<TabEntry>, Vec<TabEntry>) = std::mem::take(tabs).into_iter().partition(|tab| doomed.contains(&tab.key) && !tab.pinned);
    *tabs = kept;
    let last = tabs.len().saturating_sub(1);
    *selected = stays_on.and_then(|key| tabs.iter().position(|tab| tab.key == key)).unwrap_or((*selected).min(last));
    gone
}

impl App {
    /// Every tab of the space that is showing that a purge would close
    /// now. The other spaces are left alone: each is purged from within.
    pub fn purge_candidates(&self) -> Vec<Candidate> {
        let showing = self.current().map(|tab| tab.key);
        candidates_in(&self.tabs, showing, self.now(), self.purge_after)
    }

    /// Lists what a purge would close and waits for y/n.
    pub fn ask_purge(&mut self) {
        self.cancel_edit();
        let found = self.purge_candidates();
        if found.is_empty() {
            self.message = Some("Nothing to purge in this space: no duplicates, and no tab has gone unused for long.".into());
            return;
        }
        self.close_overlays();
        self.stop_hints();
        self.message = None;
        self.purge = Some(found);
        self.request(Request::FocusSet { mode: Mode::Nav });
        self.ensure_active();
    }

    pub(crate) fn handle_purge_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => self.purge_confirmed(),
            _ => {
                self.purge = None;
                self.ensure_active();
            }
        }
    }

    /// Closes the listed tabs. Each can be reopened like any closed tab.
    fn purge_confirmed(&mut self) {
        let Some(found) = self.purge.take() else { return };
        // The tab that is showing stays, even if that changed since the list was made.
        let showing = self.current().map(|tab| tab.key);
        let doomed: HashSet<u64> = found.iter().map(|candidate| candidate.key).filter(|key| Some(*key) != showing).collect();
        let gone = take_doomed(&mut self.tabs, &mut self.selected, &doomed);
        let count = gone.len();
        for entry in gone {
            if let Some(tab_id) = entry.tab_id {
                if self.active_sent == Some(tab_id) {
                    self.active_sent = None;
                }
                self.request(Request::TabClose { tab_id });
            } else if entry.pending {
                self.orphans.insert(entry.key);
            }
            self.remember_closed(&entry);
        }
        self.session_dirty = true;
        self.message = Some(match count {
            0 => "Nothing was closed.".to_string(),
            1 => "Closed 1 tab. u reopens it.".to_string(),
            n => format!("Closed {n} tabs. u reopens them, the last closed first."),
        });
        self.ensure_active();
    }
}

/// The question a purge asks, in place of the page: what it would close and why.
pub fn draw(buf: &mut Buffer, view: Rect, app: &App, p: &Palette) {
    let Some(found) = app.purge.as_ref() else { return };
    let width = 84.min(view.width.saturating_sub(4));
    if width < 30 || view.height < 8 {
        put(buf, view.x + 1, view.y, view.width.saturating_sub(1), "Purge these tabs? y closes them, any other key keeps them", Style::default().fg(p.yellow).bg(p.bg));
        return;
    }
    let count = |why: Why| found.iter().filter(|candidate| candidate.why == why).count();
    let mut reasons = Vec::new();
    match count(Why::Duplicate) {
        0 => {}
        1 => reasons.push("1 duplicate".to_string()),
        n => reasons.push(format!("{n} duplicates")),
    }
    if let (n @ 1.., Some(after)) = (count(Why::Stale), app.purge_after) {
        reasons.push(format!("{n} not looked at for {} or more", age(after)));
    }
    match count(Why::Similar) {
        0 => {}
        n => reasons.push(format!("{n} passed over for a newer tab of the same site")),
    }

    // As many tabs as there is room for, and how many more there are.
    let room = (view.height as usize).saturating_sub(7).max(1);
    let listed = if found.len() > room { room - 1 } else { found.len() };
    let lines = 3 + listed + usize::from(listed < found.len()) + 3;
    let x = view.x + (view.width - width) / 2;
    let mut y = view.y + (view.height.saturating_sub(lines as u16)) / 2;
    let dim = Style::default().fg(p.dim).bg(p.bg);

    let title = format!("Purge {} tab{} of ~/{}?", found.len(), if found.len() == 1 { "" } else { "s" }, app.current_space().name);
    put(buf, x, y, width, &title, Style::default().fg(p.text).bg(p.bg).add_modifier(Modifier::BOLD));
    put(buf, x, y + 1, width, &reasons.join(" · "), dim);
    y += 3;
    for candidate in found.iter().take(listed) {
        let reason = match candidate.why {
            Why::Duplicate => "duplicate".to_string(),
            Why::Stale => age(candidate.idle),
            Why::Similar => format!("{}, newer one open", age(candidate.idle)),
        };
        let right = fit(&format!("{} · {reason}", candidate.site), width as usize / 2);
        let right_w = right.width() as u16;
        put(buf, x + 2, y, width.saturating_sub(right_w + 5), &candidate.label, Style::default().fg(p.text).bg(p.bg));
        put(buf, x + width - right_w, y, right_w, &right, dim);
        y += 1;
    }
    if listed < found.len() {
        put(buf, x + 2, y, width - 2, &format!("… and {} more", found.len() - listed), dim);
        y += 1;
    }
    y += 1;
    put(buf, x, y, width, "y  close them        any other key  keep them", Style::default().fg(p.yellow).bg(p.bg));
    put(buf, x, y + 1, width, "u reopens a closed tab afterwards, the last closed first.", dim);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(key: u64, url: &str, seen: u64) -> TabEntry {
        TabEntry { key, url: url.into(), seen, ..Default::default() }
    }

    const NOW: u64 = 100 * DAY;

    fn purged(tabs: &[TabEntry], showing: Option<u64>) -> Vec<(u64, Why)> {
        candidates_in(tabs, showing, NOW, Some(7 * DAY)).into_iter().map(|c| (c.key, c.why)).collect()
    }

    #[test]
    fn of_duplicates_the_one_looked_at_last_stays() {
        let tabs = [tab(1, "https://a.example/x", NOW - 60), tab(2, "https://a.example/x/#top", NOW - 10), tab(3, "https://a.example/y", NOW)];
        assert_eq!(purged(&tabs, None), vec![(1, Why::Duplicate)]);
        // The tab that is showing is the one that stays, and so is a pinned one.
        assert_eq!(purged(&tabs, Some(1)), vec![(2, Why::Duplicate)]);
        let mut pinned = tabs.clone();
        pinned[0].pinned = true;
        assert_eq!(purged(&pinned, None), vec![(2, Why::Duplicate)]);
    }

    #[test]
    fn a_tab_not_looked_at_for_a_week_is_old() {
        let tabs = [tab(1, "https://a.example/", NOW - 8 * DAY), tab(2, "https://b.example/", NOW - 6 * DAY), tab(3, "https://c.example/", 0)];
        assert_eq!(purged(&tabs, None), vec![(1, Why::Stale)]);
        // With `purge_after_days` at 0 no tab is old.
        assert!(candidates_in(&tabs, None, NOW, None).is_empty());
    }

    #[test]
    fn a_tab_makes_way_for_a_newer_one_of_its_site() {
        let tabs = [tab(1, "https://a.example/one", NOW - 3 * DAY), tab(2, "https://www.a.example/two", NOW - DAY), tab(3, "https://b.example/", NOW - 3 * DAY)];
        assert_eq!(purged(&tabs, None), vec![(1, Why::Similar)]);
    }

    #[test]
    fn tabs_kept_on_purpose_or_in_use_stay() {
        let old = NOW - 30 * DAY;
        let mut tabs = vec![tab(1, "https://a.example/", old), tab(2, "https://b.example/", old), tab(3, "https://c.example/", old), tab(4, "", old), tab(5, "https://e.example/", old)];
        tabs[0].pinned = true;
        tabs[1].name = Some("Notes".into());
        tabs[2].audible = true;
        assert_eq!(purged(&tabs, None), vec![(5, Why::Stale)]);
        assert_eq!(purged(&tabs, Some(5)), vec![]);
    }

    #[test]
    fn ages_read_naturally() {
        assert_eq!(age(9 * DAY + 5), "9 days");
        assert_eq!(age(30 * 3600), "30 hours");
        assert_eq!(age(3600), "1 hour");
        assert_eq!(age(59), "under an hour");
    }
}
