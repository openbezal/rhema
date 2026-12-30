//! Services behind the desk: each owns its threads and talks to the UI thread through messages.

pub mod keys;
pub mod persist;
pub mod remote;

use std::sync::Arc;

use rhema_ui::data::DataEvent;

/// Hands an event to the UI thread, from any thread.
pub type Emit = Arc<dyn Fn(DataEvent) + Send + Sync>;
