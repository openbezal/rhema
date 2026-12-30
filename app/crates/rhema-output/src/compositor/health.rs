//! How the picture is doing, in terms the operator understands. Written by the compositor and
//! its watchdog, read by the app.

use rhema_core::{OutputId, PresentRev};

use crate::video::VideoProblem;

/// Something the operator must know about the picture on every output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// A theme is missing or could not be drawn; a plain one is showing (OUT-17).
    PlainTheme,
    /// The words could not be drawn at all; outputs keep the last picture.
    HoldingLastPicture,
    /// Drawing has not finished in time; it is restarted if it stays stuck.
    NotResponding,
    /// Drawing kept failing and was stopped. Clear and Black still work.
    Stopped,
}

impl Problem {
    pub fn message(self) -> &'static str {
        match self {
            Problem::PlainTheme => "A theme could not be shown, so a plain one is on screen instead.",
            Problem::HoldingLastPicture => "The new picture could not be drawn. The last one is still on screen. Clear and Black still work.",
            Problem::NotResponding => "Drawing the picture is taking too long. Clear and Black still work.",
            Problem::Stopped => "Drawing has stopped after several failures. Clear and Black still work.",
        }
    }
}

/// A snapshot for the app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Health {
    pub problem: Option<Problem>,
    /// Times drawing was restarted after a crash, a lost graphics device or a hang.
    pub recoveries: u64,
    /// Outputs that cannot show all the words of what is Live, even at the smallest size.
    pub cut_off: Vec<OutputId>,
    /// A theme in use whose video is not playing, by name, and why.
    pub video: Option<(String, VideoProblem)>,
}

/// Where each part of the verses on screen ends, as a count of words from their start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WordEnds {
    pub primary: Vec<usize>,
    pub secondary: Option<Vec<usize>>,
}

/// How many parts each output needs for the content at `rev`, by its own theme and size.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    pub rev: PresentRev,
    pub by_output: Vec<(OutputId, u16)>,
}

impl Parts {
    pub fn of(&self, id: OutputId) -> u16 {
        self.by_output.iter().find(|(o, _)| *o == id).map_or(1, |(_, n)| *n)
    }
}
