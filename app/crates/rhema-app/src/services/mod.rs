//! Background services. Each owns its threads and reaches the desk only through `AppHandle::update`.

pub mod keys;
pub mod listen;
pub mod outputs;
pub mod persist;
pub mod remote;
pub mod setup;
pub mod update;
pub mod songs;
pub mod themes;
#[cfg(windows)]
pub mod windows_setup;

use std::sync::Arc;

use rhema_ui::data::DataEvent;

/// Hands an event to the UI thread, from any thread.
pub type Emit = Arc<dyn Fn(DataEvent) + Send + Sync>;
