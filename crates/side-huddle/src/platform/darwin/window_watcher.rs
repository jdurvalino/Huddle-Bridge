//! Window watcher — follows the meeting window while a meeting is active.
//!
//! Every 3 s it lists the windows of the meeting app and lets
//! `crate::meeting_window` decide which one is the meeting.  It reports the
//! meeting title when it becomes known or changes, and, once, that the meeting
//! window was closed.  The latter fires `MeetingEnded` without waiting for the
//! 20-second audio grace period.
//!
//! When it is not clear which window is the meeting, it reports nothing: the
//! recording then has no title and ends by the audio.
//!
//! The watcher stops when the `WindowWatcher` is dropped.

use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender};
use std::thread;
use std::time::Duration;

use super::window::{cg_window_owner, list_windows};
use crate::meeting_window::{Change, Tracker};

const WINDOW_POLL_INTERVAL: Duration = Duration::from_secs(3);

pub(crate) struct WindowWatcher {
    stop_tx: SyncSender<()>,
}

impl WindowWatcher {
    /// Watch the windows of `app` (friendly name, e.g. "Microsoft Teams").
    ///
    /// - `on_title(title)` — the meeting title became known or changed.
    /// - `on_closed()` — the meeting window was closed; called at most once.
    pub(crate) fn start(
        app:       String,
        on_closed: impl Fn()       + Send + 'static,
        on_title:  impl Fn(String) + Send + 'static,
    ) -> Self {
        let (stop_tx, stop_rx) = sync_channel::<()>(1);
        thread::spawn(move || {
            let owner = cg_window_owner(&app);
            let mut tracker = Tracker::default();
            while let Err(RecvTimeoutError::Timeout) = stop_rx.recv_timeout(WINDOW_POLL_INTERVAL) {
                let on_screen = list_windows(&owner, true);
                let all = list_windows(&owner, false);
                match tracker.look(&app, &on_screen, &all) {
                    Some(Change::Title(title)) => on_title(title),
                    Some(Change::Closed) => {
                        on_closed();
                        return;
                    }
                    None => {}
                }
            }
        });
        WindowWatcher { stop_tx }
    }
}

impl Drop for WindowWatcher {
    fn drop(&mut self) {
        let _ = self.stop_tx.try_send(());
    }
}
