//! Tells the meeting window apart from the other windows of the same app.
//!
//! One rule for everything that needs that window: the title of the
//! recording, noticing that the meeting was closed, and speaker detection.
//! Pure logic over window titles, so it can be tested on any platform.
//!
//! Teams puts the current tab first in its main window, and usually the
//! organisation and the account after it:
//!
//! ```text
//! Chat | Someone | Contoso | user@contoso.com | Microsoft Teams   main window
//! Weekly sync | Microsoft Teams                                   meeting
//! Reunião em modo compacto | Weekly sync | Microsoft Teams        small floating view
//! ```
//!
//! A wrong title, or a recording cut short by some other window, is worse
//! than no title and a slower ending.  So whenever the titles leave a doubt
//! the answer is "don't know".

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

/// A window of the meeting app.
#[derive(Debug, Clone)]
pub(crate) struct Window {
    pub(crate) id:    u32,
    pub(crate) title: String,
    pub(crate) area:  f64,
}

/// What a title says about its window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The app's main window, a helper, or a window with no usable title.
    NotMeeting,
    /// The meeting, with its clean title.
    Meeting(String),
    /// The floating view Teams shows while the meeting window is out of sight.
    /// It comes and goes during the meeting.
    Compact(Option<String>),
    /// Meeting or main window: the title fits both.  Carries the title it has
    /// if it is the meeting.
    Unsure(Option<String>),
}

/// The meeting window among the open ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pick {
    pub(crate) id:    u32,
    pub(crate) title: Option<String>,
    /// Closing this window means the meeting is over.
    pub(crate) ends_meeting: bool,
}

/// Tabs of the Teams main window, in the languages the app is used in here:
/// English, Portuguese and Spanish.
const TEAMS_TABS: &[&str] = &[
    "activity", "chat", "teams", "teams and channels", "calendar", "calls", "files", "apps",
    "settings", "search", "help", "more", "home", "people", "copilot", "onedrive", "viva engage",
    "atividade", "equipes", "equipas", "equipes e canais", "equipas e canais", "calendário",
    "chamadas", "ligações", "arquivos", "ficheiros", "aplicativos", "aplicações", "configurações",
    "definições", "pesquisar", "pesquisa", "ajuda", "mais", "início", "página inicial", "pessoas",
    "actividad", "equipos", "equipos y canales", "calendario", "llamadas", "archivos",
    "aplicaciones", "configuración", "buscar", "búsqueda", "ayuda", "más", "inicio", "personas",
];

const TEAMS_COMPACT: &[&str] = &[
    "meeting compact view", "reunião em modo compacto", "modo compacto da reunião",
    "exibição compacta da reunião", "vista compacta de la reunión",
];

/// Teams windows that are neither.
const TEAMS_HELPERS: &[&str] = &[
    "teams nrc", "sharing control bar", "barra de controle de compartilhamento",
    "barra de control de uso compartido",
];

fn listed(list: &[&str], s: &str) -> bool {
    let s = s.to_lowercase();
    list.contains(&s.as_str())
}

/// Classifies a window of `app` by its title.
pub(crate) fn classify(app: &str, title: &str) -> Kind {
    let title = title.trim();
    if title.is_empty() || title == app { return Kind::NotMeeting; }
    let lower_app = app.to_lowercase();
    if lower_app.contains("teams") { return classify_teams(title); }
    if lower_app.contains("zoom") {
        let t = title.to_lowercase();
        let main = ["zoom", "zoom.us", "zoom meetings", "zoom cloud meetings", "settings"];
        if listed(&main, title) || t.starts_with("zoom workplace") { return Kind::NotMeeting; }
    }
    if lower_app.contains("google meet") && crate::apps::identify_by_window_title(title).is_none() {
        return Kind::NotMeeting; // some other browser window
    }
    Kind::Meeting(title.to_owned())
}

fn classify_teams(title: &str) -> Kind {
    let mut parts: Vec<&str> = title.split(" | ").map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.last() == Some(&"Microsoft Teams") { parts.pop(); }

    // "… | organisation | account": neither belongs in a meeting title.
    let account = parts.last().is_some_and(|p| p.contains('@') && !p.contains(' '));
    if account {
        parts.pop();
        if parts.len() > 1 { parts.pop(); }
    }

    let Some(&first) = parts.first() else { return Kind::NotMeeting };
    if listed(TEAMS_COMPACT, first) { return Kind::Compact(clean(&parts[1..])); }
    if listed(TEAMS_TABS, first) || listed(TEAMS_HELPERS, first) { return Kind::NotMeeting; }
    match (account, parts.len()) {
        (false, _) => clean(&parts).map_or(Kind::NotMeeting, Kind::Meeting),
        // One name before the account: a meeting, or an app pinned to the main
        // window, or a tab in a language not listed above.
        (true, 1)  => Kind::Unsure(clean(&parts)),
        // More than one looks like "tab | conversation", but could be a meeting
        // with a bar in its name.
        (true, _)  => Kind::Unsure(None),
    }
}

/// `classify` for a window among others: the main window shows which
/// organisation the user is in, so it can be dropped from the title even when
/// no account follows it.
fn classify_among(app: &str, title: &str, windows: &[Window]) -> Kind {
    let kind = classify(app, title);
    let Kind::Meeting(name) = &kind else { return kind };
    let organisation = |w: &Window| {
        let t = w.title.trim();
        let mut parts = t.strip_suffix(" | Microsoft Teams").unwrap_or(t).rsplit(" | ");
        let account = parts.next()?;
        if !account.contains('@') || account.contains(' ') { return None; }
        parts.next().map(str::to_owned)
    };
    windows.iter().filter_map(organisation)
        .find_map(|org| name.strip_suffix(&org)?.strip_suffix(" | ").map(str::to_owned))
        .map_or(kind.clone(), Kind::Meeting)
}

/// Picks the meeting window of `app`, or `None` when it is not clear which one
/// it is.
pub(crate) fn pick(app: &str, windows: &[Window]) -> Option<Pick> {
    let kinds: Vec<(&Window, Kind)> = windows.iter()
        .map(|w| (w, classify_among(app, &w.title, windows)))
        .collect();

    let largest = |wanted: &dyn Fn(&Kind) -> bool| kinds.iter()
        .filter(|(_, k)| wanted(k))
        .max_by(|a, b| a.0.area.total_cmp(&b.0.area))
        .map(|(w, _)| w.id);
    let mut names: Vec<&String> = kinds.iter().filter_map(|(_, k)| match k {
        Kind::Meeting(t) | Kind::Compact(Some(t)) => Some(t),
        _ => None,
    }).collect();
    names.sort();
    names.dedup();

    match names[..] {
        [name] => {
            let title = Some(name.clone());
            if let Some(id) = largest(&|k| matches!(k, Kind::Meeting(_))) {
                return Some(Pick { id, title, ends_meeting: true });
            }
            let id = largest(&|k| matches!(k, Kind::Compact(Some(_))))?;
            return Some(Pick { id, title, ends_meeting: false });
        }
        [] => {}
        _  => return None, // two different meetings, or a chat in its own window
    }

    // Nothing certain.  A doubtful window is the meeting only when the main
    // window is also open, and it is the only doubtful one.
    let main_open = kinds.iter().any(|(w, k)| *k == Kind::NotMeeting && !w.title.trim().is_empty()
        && w.title.trim() != app);
    let mut unsure = kinds.iter().filter(|(_, k)| matches!(k, Kind::Unsure(_)));
    match (unsure.next(), unsure.next()) {
        (Some((w, Kind::Unsure(Some(t)))), None) if main_open =>
            Some(Pick { id: w.id, title: Some(t.clone()), ends_meeting: false }),
        _ => None,
    }
}

/// Follows the meeting window from one look to the next.
#[derive(Default)]
pub(crate) struct Tracker {
    current: Option<Pick>,
    title:   Option<String>,
    missing: bool,
    /// The window followed is gone, but another one could be the meeting.
    lost:    bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Change { Title(String), Closed }

impl Tracker {
    /// `on_screen` are the windows visible now; `all` also has the hidden and
    /// minimised ones.
    pub(crate) fn look(&mut self, app: &str, on_screen: &[Window], all: &[Window]) -> Option<Change> {
        // Stay with a window that is known to be the meeting, whatever else opens.
        if let Some(cur) = self.current.clone().filter(|c| c.ends_meeting) {
            match all.iter().find(|w| w.id == cur.id) {
                Some(w) => {
                    self.missing = false;
                    match classify_among(app, &w.title, all) {
                        Kind::Meeting(t) => return self.rename(Some(t)),
                        // Titles can be blank for a moment.
                        _ if w.title.trim().is_empty() => return None,
                        // The window shows something else now: it is no longer proof
                        // of anything.
                        _ => self.current = None,
                    }
                }
                None => {
                    // Gone.  The meeting may have moved to another window with the
                    // same name, so make sure on the next look before calling it
                    // closed.
                    if !pick(app, on_screen).is_some_and(|p| p.title == self.title) {
                        if !self.missing { self.missing = true; return None; }
                        self.missing = false;
                        self.current = None;
                        // With another possible meeting still open, this may have
                        // been only a chat.  Leave the ending to the audio.
                        self.lost = all.iter()
                            .any(|w| classify_among(app, &w.title, all) != Kind::NotMeeting);
                        return (!self.lost).then_some(Change::Closed);
                    }
                }
            }
        }
        self.missing = false;
        let found = pick(app, on_screen)?;
        // Don't take the name of whatever window was left behind.
        if self.lost && found.title != self.title { return None; }
        self.lost = false;
        let title = found.title.clone();
        self.current = Some(found);
        self.rename(title)
    }

    fn rename(&mut self, title: Option<String>) -> Option<Change> {
        if title.is_none() || title == self.title { return None; }
        self.title = title.clone();
        title.map(Change::Title)
    }
}

// ── Title clean-up ────────────────────────────────────────────────────────────

/// Joins the parts and drops what Teams adds around the name: a leading time
/// range and trailing channel or room tags.
///
/// "2:05-2:30 Product Day | Platform [Virtual] (General)" → "Product Day | Platform"
fn clean(parts: &[&str]) -> Option<String> {
    let full = parts.join(" | ");
    let mut s = strip_time_range(&full).trim();
    while let Some(start) = trailing_tag(s) { s = s[..start].trim_end(); }
    let s = if s.is_empty() { full.trim() } else { s };
    (!s.is_empty()).then(|| s.to_owned())
}

/// Start of a "[…]" or "(…)" at the very end.
fn trailing_tag(s: &str) -> Option<usize> {
    let body = s.strip_suffix([']', ')'])?;
    let start = body.rfind(['[', '(', ']', ')'])?;
    body[start..].starts_with(['[', '(']).then_some(start)
}

fn strip_time_range(s: &str) -> &str {
    let Some(rest) = strip_time(s) else { return s };
    let rest = rest.trim_start().strip_prefix(['-', '–', '—'])
        .and_then(|r| strip_time(r.trim_start()))
        .unwrap_or(rest);
    // "10:30x" is part of a name.
    if rest.starts_with(char::is_whitespace) { rest } else { s }
}

/// Drops "h:mm", "hh:mm" and an optional AM/PM from the start.
fn strip_time(s: &str) -> Option<&str> {
    let hours = s.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=2).contains(&hours) { return None; }
    let rest = s[hours..].strip_prefix(':')?;
    if rest.bytes().take_while(u8::is_ascii_digit).count() != 2 { return None; }
    let rest = &rest[2..];
    let t = rest.trim_start();
    Some(t.strip_prefix("AM").or_else(|| t.strip_prefix("PM"))
        .filter(|r| !r.starts_with(char::is_alphanumeric))
        .unwrap_or(rest))
}

#[cfg(test)]
#[path = "meeting_window_tests.rs"]
mod tests;
