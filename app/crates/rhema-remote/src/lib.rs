//! HTTP and OSC remote control, mapped to `rhema-core` actions (CTL §3).
//!
//! The servers never touch app state. Each accepted command becomes a [`RemoteRequest`] carrying a
//! `rhema-core` action and `Source::Operator(OperatorVia::Remote)`, sent over a bounded channel to the
//! app, which runs it through `Core::apply` on the UI thread and answers on the request's reply
//! channel. HTTP waits up to 2 s for that answer and reports what `Core` actually did (CTL-29).
//! `/status` is served from a snapshot the app publishes (ARCH-29) via a [`StatusFn`].
#![forbid(unsafe_code)]

use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;

use rhema_core::{Action, OperatorVia, Outcome, Source};

pub mod auth;
pub mod command;
pub mod http;
pub mod osc;
pub mod status;

pub use command::{CommandError, WIRE_COMMANDS, WireValue, parse_command};
pub use http::{HttpConfig, HttpServer};
pub use osc::{OscConfig, OscServer};
pub use status::{OutputStatus, StatusExtras, StatusSnapshot};

/// The source every remote command is dispatched with.
pub const REMOTE_SOURCE: Source = Source::Operator(OperatorVia::Remote);

/// Which protocol a command arrived on (for the Settings command log, CTL-30).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    Http,
    Osc,
}

impl fmt::Display for Proto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Proto::Http => "HTTP",
            Proto::Osc => "OSC",
        })
    }
}

/// One command for the app to apply.
#[derive(Debug)]
pub struct RemoteRequest {
    pub action: Action,
    pub source: Source,
    /// The wire name it arrived as.
    pub wire: &'static str,
    pub proto: Proto,
    pub peer: SocketAddr,
    /// HTTP waits on this; OSC has no reply channel and sends `None`.
    pub reply: Option<SyncSender<RemoteReply>>,
    /// Set when the sender stopped waiting and told its client the command was not applied.
    pub abandoned: Arc<AtomicBool>,
}

impl RemoteRequest {
    /// Whether the client has already been told this command was not applied (HTTP 503 after the
    /// reply timeout). The app must check this before applying and skip the command if set, so a
    /// backlog built while the UI thread was busy is not replayed on air later.
    pub fn is_abandoned(&self) -> bool {
        self.abandoned.load(Ordering::Acquire)
    }

    /// Answers the request; a closed reply channel (client timed out) is ignored.
    pub fn respond(self, reply: RemoteReply) {
        if let Some(tx) = self.reply {
            let _ = tx.try_send(reply);
        }
    }
}

/// What `Core` did with a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteReply {
    pub outcome: Outcome,
    /// The newest revision after the apply.
    pub live_revision: u64,
}

/// Reads the latest published status snapshot.
pub type StatusFn = Arc<dyn Fn() -> Arc<StatusSnapshot> + Send + Sync>;

/// The last 50 remote commands, owned by the app (not shared) and shown in Settings (CTL-30).
#[derive(Clone, Debug, Default)]
pub struct CommandLog {
    entries: std::collections::VecDeque<CommandLogEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandLogEntry {
    pub at_ms: i64,
    pub proto: Proto,
    pub peer: SocketAddr,
    pub wire: &'static str,
    pub outcome: String,
}

impl CommandLog {
    pub const CAPACITY: usize = 50;

    pub fn push(&mut self, e: CommandLogEntry) {
        if self.entries.len() == Self::CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back(e);
    }

    /// Newest first.
    pub fn entries(&self) -> impl Iterator<Item = &CommandLogEntry> {
        self.entries.iter().rev()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_log_keeps_the_last_fifty() {
        let mut log = CommandLog::default();
        let peer: SocketAddr = "127.0.0.1:9".parse().unwrap();
        for i in 0..60 {
            log.push(CommandLogEntry {
                at_ms: i,
                proto: Proto::Osc,
                peer,
                wire: "next",
                outcome: "applied".into(),
            });
        }
        assert_eq!(log.len(), 50);
        assert_eq!(log.entries().next().unwrap().at_ms, 59);
        assert_eq!(log.entries().last().unwrap().at_ms, 10);
    }
}
