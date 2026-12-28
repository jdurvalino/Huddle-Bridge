//! All names, organisations and accounts are invented.

use super::*;

const TEAMS: &str = "Microsoft Teams";
const MAIN: &str = "Chat | Projeto X - Semanal | EMPRESA EXEMPLO S.L. | ana@exemplo.com | Microsoft Teams";

fn win(id: u32, title: &str, area: f64) -> Window { Window { id, title: title.into(), area } }
fn meeting(t: &str) -> Kind { Kind::Meeting(t.into()) }

fn title_of(windows: &[Window]) -> Option<String> { pick(TEAMS, windows).and_then(|p| p.title) }

#[test]
fn main_window_is_never_the_meeting() {
    for t in [MAIN,
              "Chat | Projeto X - Semanal | EMPRESA EXEMPLO S.L. | ana@exemplo.com",
              "Calendar | Microsoft Teams", "Calendário | Microsoft Teams",
              "Calendário | EMPRESA EXEMPLO | ana@exemplo.com | Microsoft Teams",
              "Atividade | EMPRESA EXEMPLO | ana@exemplo.com", "Equipes | Canal Geral | Microsoft Teams",
              "Llamadas | Microsoft Teams", "Chat | Bruno Exemplo | Microsoft Teams",
              "Sharing control bar | Microsoft Teams", "Microsoft Teams", "", "  "] {
        assert_eq!(classify(TEAMS, t), Kind::NotMeeting, "{t:?}");
    }
}

#[test]
fn meeting_titles_are_clean() {
    for (raw, want) in [
        ("Responder dúvidas | Microsoft Teams", "Responder dúvidas"),
        ("Responder dúvidas", "Responder dúvidas"),
        ("Bruno Exemplo | Microsoft Teams", "Bruno Exemplo"),
        ("Chat sem nome | Microsoft Teams", "Chat sem nome"),
        ("Chat com o time de vendas | Microsoft Teams", "Chat com o time de vendas"),
        ("2:05-2:30 Dia do Produto | Plataforma [Virtual] (Geral) | Microsoft Teams", "Dia do Produto | Plataforma"),
        ("10:30 AM – 11:00 AM Revisão | Microsoft Teams", "Revisão"),
        ("10:30h Revisão", "10:30h Revisão"),
        ("(Interno) Projeto X | Microsoft Teams", "(Interno) Projeto X"),
        ("(Interno)", "(Interno)"),
        ("Fechamento 12:00", "Fechamento 12:00"),
    ] {
        assert_eq!(classify(TEAMS, raw), meeting(want), "{raw:?}");
    }
}

#[test]
fn other_apps() {
    assert_eq!(classify("Zoom", "Zoom Workplace"), Kind::NotMeeting);
    assert_eq!(classify("Zoom", "Zoom Meeting"), meeting("Zoom Meeting"));
    assert_eq!(classify("Google Meet", "Notícias - Google Chrome"), Kind::NotMeeting);
    assert!(matches!(classify("Google Meet", "Google Meet - Semanal"), Kind::Meeting(_)));
}

#[test]
fn reported_case_chat_window_beside_the_meeting() {
    // The main window comes first and is larger.
    let w = [win(1, MAIN, 900.0), win(2, "Responder dúvidas | Microsoft Teams", 800.0)];
    assert_eq!(pick(TEAMS, &w), Some(Pick { id: 2, title: Some("Responder dúvidas".into()), ends_meeting: true }));

    // The same if the meeting window also shows organisation and account. That
    // shape is less certain, so closing it alone does not end the recording.
    let w = [win(1, MAIN, 900.0),
             win(2, "Responder dúvidas | EMPRESA EXEMPLO S.L. | ana@exemplo.com | Microsoft Teams", 800.0)];
    assert_eq!(pick(TEAMS, &w), Some(Pick { id: 2, title: Some("Responder dúvidas".into()), ends_meeting: false }));
}

#[test]
fn no_title_when_in_doubt() {
    // Only the main window.
    assert_eq!(title_of(&[win(1, MAIN, 900.0)]), None);
    // An app or a tab this code does not know, alone: could be the main window.
    assert_eq!(title_of(&[win(1, "Aprovações | EMPRESA EXEMPLO | ana@exemplo.com", 900.0)]), None);
    // Two windows that could both be a meeting.
    assert_eq!(title_of(&[win(1, "Semanal | Microsoft Teams", 9.0), win(2, "Bruno Exemplo | Microsoft Teams", 8.0)]), None);
    // "tab in another language | conversation | organisation | account".
    assert_eq!(title_of(&[win(1, "Unterhaltung | Bruno | EXEMPLO | ana@exemplo.com", 9.0), win(2, MAIN, 8.0)]), None);
    // No permission to read titles.
    assert_eq!(title_of(&[win(1, "", 900.0), win(2, "", 800.0)]), None);
}

#[test]
fn title_never_has_organisation_or_account() {
    for t in ["Semanal | EMPRESA EXEMPLO | ana@exemplo.com | Microsoft Teams",
              "Semanal | EMPRESA EXEMPLO | ana@exemplo.com", "ana@exemplo.com", MAIN,
              "Reunião em modo compacto | Semanal | EMPRESA EXEMPLO | ana@exemplo.com | Microsoft Teams"] {
        for w in [vec![win(1, t, 1.0)], vec![win(1, t, 1.0), win(2, "Chat | Microsoft Teams", 2.0)]] {
            if let Some(got) = title_of(&w) { assert_eq!(got, "Semanal"); }
        }
    }
    let w = [win(1, MAIN, 9.0), win(2, "Semanal | EMPRESA EXEMPLO S.L. | Microsoft Teams", 8.0)];
    assert_eq!(title_of(&w).as_deref(), Some("Semanal"));
}

#[test]
fn compact_view_gives_the_title_but_does_not_end_the_meeting() {
    let w = [win(1, MAIN, 900.0), win(3, "Reunião em modo compacto | Semanal | Microsoft Teams", 60.0)];
    assert_eq!(pick(TEAMS, &w), Some(Pick { id: 3, title: Some("Semanal".into()), ends_meeting: false }));
    let w = [win(3, "Reunião em modo compacto | Microsoft Teams", 60.0), win(1, MAIN, 900.0)];
    assert_eq!(pick(TEAMS, &w), None);
}

/// Runs the looks and returns every change, with hidden windows visible to `all`.
fn follow(looks: &[(&[Window], &[Window])]) -> Vec<Option<Change>> {
    let mut t = Tracker::default();
    looks.iter().map(|(screen, hidden)| {
        let all: Vec<Window> = screen.iter().chain(hidden.iter()).cloned().collect();
        t.look(TEAMS, screen, &all)
    }).collect()
}

fn named(t: &str) -> Option<Change> { Some(Change::Title(t.into())) }

#[test]
fn closing_the_meeting_ends_it_and_closing_teams_main_window_does_not() {
    let (main, call) = (win(1, MAIN, 900.0), win(2, "Semanal | Microsoft Teams", 800.0));
    let both = [main.clone(), call.clone()];
    assert_eq!(follow(&[(&both, &[]), (&both, &[]), (&[call.clone()], &[]), (&[call], &[])]),
               [named("Semanal"), None, None, None]);
    assert_eq!(follow(&[(&both, &[]), (&[main.clone()], &[]), (&[main], &[])]),
               [named("Semanal"), None, Some(Change::Closed)]);
}

#[test]
fn hiding_or_replacing_the_meeting_window_does_not_end_it() {
    let (main, call) = (win(1, MAIN, 900.0), win(2, "Semanal | Microsoft Teams", 800.0));
    let compact = win(3, "Reunião em modo compacto | Semanal | Microsoft Teams", 60.0);
    let again = win(4, "Semanal | Microsoft Teams", 800.0);
    // Minimised: still in the full list.
    assert_eq!(follow(&[(&[main.clone(), call.clone()], &[]), (&[main.clone()], &[call.clone()]),
                        (&[main.clone()], &[call.clone()])]),
               [named("Semanal"), None, None]);
    // Moved to the compact view and back to a new window, which then closes.
    assert_eq!(follow(&[(&[call], &[]), (&[main.clone(), compact], &[]), (&[main.clone()], &[]),
                        (&[main.clone()], &[]), (&[main.clone(), again], &[]), (&[main.clone()], &[]), (&[main], &[])]),
               [named("Semanal"), None, None, None, None, None, Some(Change::Closed)]);
}

#[test]
fn a_chat_opened_in_its_own_window_changes_nothing() {
    let (call, chat) = (win(2, "Semanal | Microsoft Teams", 800.0), win(5, "Bruno Exemplo | Microsoft Teams", 900.0));
    assert_eq!(follow(&[(&[call.clone()], &[]), (&[chat.clone(), call.clone()], &[]), (&[call.clone()], &[])]),
               [named("Semanal"), None, None]);
    // Nor does it take over the title when the meeting closes first.  The two
    // look alike, so the recording is left to end by the audio.
    assert_eq!(follow(&[(&[call.clone()], &[]), (&[chat.clone(), call], &[]), (&[chat.clone()], &[]), (&[chat.clone()], &[]), (&[chat], &[])]),
               [named("Semanal"), None, None, None, None]);
}

#[test]
fn closing_a_chat_taken_for_the_meeting_does_not_end_it() {
    let (call, chat) = (win(2, "Semanal | Microsoft Teams", 800.0), win(5, "Bruno Exemplo | Microsoft Teams", 900.0));
    // The meeting is minimised, so only the chat is in sight.
    let changes = follow(&[(&[chat], &[call.clone()]), (&[], &[call.clone()]), (&[], &[call.clone()]), (&[], &[call])]);
    assert!(!changes.contains(&Some(Change::Closed)));
}

#[test]
fn nothing_ends_when_the_meeting_was_never_identified() {
    let odd = win(1, "Aprovações | EMPRESA EXEMPLO | ana@exemplo.com", 900.0);
    assert_eq!(follow(&[(&[odd], &[]), (&[], &[]), (&[], &[])]), [None, None, None]);
}

#[test]
fn title_follows_a_renamed_meeting() {
    assert_eq!(follow(&[(&[win(2, "Bruno Exemplo | Microsoft Teams", 8.0)], &[]),
                        (&[win(2, "", 8.0)], &[]),
                        (&[win(2, "Bruno Exemplo e mais 2 | Microsoft Teams", 8.0)], &[])]),
               [named("Bruno Exemplo"), None, named("Bruno Exemplo e mais 2")]);
}
