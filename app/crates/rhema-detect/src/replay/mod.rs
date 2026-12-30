//! The regression corpus (§5): the replay format (`meta.json`, `events.jsonl`, `expect.jsonl`),
//! a [`Session`] that drives the real actor plus the real `rhema-core` reducer on a replay clock,
//! expectation checking and the §5.4 metrics.

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use rhema_core::canon;
use rhema_core::{
    Action, Core, Input as CoreInput, OperatorVia, Passage, PassageRef, SessionRev, Source,
    TranslationCode,
};
use serde::{Deserialize, Serialize};

use crate::clock::{Clock, ManualClock, Millis};
use crate::detector::{DetectionEvent, Detector, Emitted, Input, RunId, Settings, Transcript};
use crate::paraphrase::Reason;
use crate::reading::ReadingEvent;
use crate::testing::{FixtureBible, FixtureSearch};

mod case;
mod check;
mod metrics;
mod session;
#[cfg(test)]
mod tests;

pub use case::*;
pub use check::*;
pub use metrics::*;
pub use session::*;
