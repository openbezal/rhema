//! Wire commands and their mapping to `rhema-core` actions (CTL §3 "Command mapping").
//!
//! HTTP and OSC both decode into a [`WireValue`] and go through [`parse_command`], so value
//! coercion and clamping are identical on both protocols (CTL-27).

use rhema_core::{Action, TranslationCode};

/// What a remote command asks `Core` to do.
///
/// Most commands are plain [`Action`]s. `theme.set`, `output.fade`, `detect.threshold` and
/// `present.detection(n)` are in the CTL §1 table but not yet variants of `rhema_core::Action`;
/// they are carried here with their registry ids until `rhema-core` grows them.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteAction {
    Core(Action),
    /// `theme.set(name)` — case-insensitive theme name.
    ThemeSet(String),
    /// `output.fade(level)` — master program opacity, 0.0–1.0.
    OutputFade(f32),
    /// `detect.threshold(value)` — automatic-present confidence, 0.5–1.0.
    DetectThreshold(f32),
    /// `present.detection(n)` — the n-th Direct reference as numbered on screen, 1–9.
    PresentDetection(u8),
}

impl RemoteAction {
    /// The registry id (CTL §1), as used in logs and `/actions`.
    pub fn id(&self) -> &'static str {
        match self {
            RemoteAction::Core(a) => a.id(),
            RemoteAction::ThemeSet(_) => "theme.set",
            RemoteAction::OutputFade(_) => "output.fade",
            RemoteAction::DetectThreshold(_) => "detect.threshold",
            RemoteAction::PresentDetection(_) => "present.detection",
        }
    }
}

/// The type of value a command takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    None,
    Bool,
    /// Normalised float 0–1 (ints > 1 are percent).
    Unit,
    /// Integer 1–9.
    Index,
    /// Free text (theme name).
    Text,
    /// Translation code.
    Code,
}

impl ValueKind {
    pub fn name(self) -> &'static str {
        match self {
            ValueKind::None => "none",
            ValueKind::Bool => "bool",
            ValueKind::Unit => "float 0-1",
            ValueKind::Index => "int 1-9",
            ValueKind::Text => "string",
            ValueKind::Code => "translation code",
        }
    }
}

/// One row of the wire table.
#[derive(Clone, Copy, Debug)]
pub struct WireSpec {
    pub name: &'static str,
    pub value: ValueKind,
    pub action: &'static str,
    pub description: &'static str,
}

/// Every remote command. The first 12 are the wire names controllers in the field depend on
/// (CTL-24); the rest were added for #176 and keyboard parity.
pub const WIRE_COMMANDS: &[WireSpec] = &[
    WireSpec {
        name: "next",
        value: ValueKind::None,
        action: "queue.next",
        description: "Present the next Queue row",
    },
    WireSpec {
        name: "prev",
        value: ValueKind::None,
        action: "queue.prev",
        description: "Present the previous Queue row",
    },
    WireSpec {
        name: "show",
        value: ValueKind::None,
        action: "live.set",
        description: "Go on air",
    },
    WireSpec {
        name: "hide",
        value: ValueKind::None,
        action: "live.set",
        description: "Go off air",
    },
    WireSpec {
        name: "on_air",
        value: ValueKind::Bool,
        action: "live.set",
        description: "Set on air",
    },
    WireSpec {
        name: "theme",
        value: ValueKind::Text,
        action: "theme.set",
        description: "Set the main output's theme by name",
    },
    WireSpec {
        name: "opacity",
        value: ValueKind::Unit,
        action: "output.fade",
        description: "Set program opacity 0-1",
    },
    WireSpec {
        name: "confidence",
        value: ValueKind::Unit,
        action: "detect.threshold",
        description: "Set the automatic-present confidence threshold (clamped 0.5-1)",
    },
    WireSpec {
        name: "send_to_live",
        value: ValueKind::None,
        action: "present.preview",
        description: "Present Preview to Live",
    },
    WireSpec {
        name: "bible_next",
        value: ValueKind::None,
        action: "verse.next",
        description: "Present the next verse straight to Live",
    },
    WireSpec {
        name: "bible_prev",
        value: ValueKind::None,
        action: "verse.prev",
        description: "Present the previous verse straight to Live",
    },
    WireSpec {
        name: "add_to_queue",
        value: ValueKind::None,
        action: "queue.add",
        description: "Add Preview to the Queue",
    },
    WireSpec {
        name: "auto_broadcast",
        value: ValueKind::None,
        action: "auto.toggle",
        description: "Toggle Auto",
    },
    WireSpec {
        name: "set_auto_broadcast",
        value: ValueKind::Bool,
        action: "auto.set",
        description: "Set Auto",
    },
    WireSpec {
        name: "black",
        value: ValueKind::None,
        action: "output.black",
        description: "Toggle Black on every output",
    },
    WireSpec {
        name: "clear",
        value: ValueKind::None,
        action: "output.clear",
        description: "Clear Live",
    },
    WireSpec {
        name: "present_detection",
        value: ValueKind::Index,
        action: "present.detection",
        description: "Present the n-th Direct reference (1-9)",
    },
    WireSpec {
        name: "follow",
        value: ValueKind::None,
        action: "follow.toggle",
        description: "Toggle Follow",
    },
    WireSpec {
        name: "set_follow",
        value: ValueKind::Bool,
        action: "follow.set",
        description: "Set Follow",
    },
    WireSpec {
        name: "translation",
        value: ValueKind::Code,
        action: "translation.set",
        description: "Set the primary translation by code",
    },
];

pub fn spec(name: &str) -> Option<&'static WireSpec> {
    WIRE_COMMANDS.iter().find(|s| s.name == name)
}

/// A decoded argument, before coercion.
#[derive(Clone, Debug, PartialEq)]
pub enum WireValue {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// Arrays, objects, blobs … — never valid.
    Unsupported(String),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    #[error("unknown command {0:?}")]
    Unknown(String),
    #[error("{command} needs a value ({expected})")]
    MissingValue {
        command: &'static str,
        expected: &'static str,
    },
    #[error("{0} takes no value")]
    UnexpectedValue(&'static str),
    #[error("{command}: expected {expected}, got {got}")]
    BadValue {
        command: &'static str,
        expected: &'static str,
        got: String,
    },
}

/// Longest theme name accepted over the wire.
const MAX_TEXT: usize = 200;

/// Maps a wire command and its value to a [`RemoteAction`]. Callers that ignore extra arguments
/// (OSC) pass [`WireValue::None`] for argument-free commands.
pub fn parse_command(name: &str, value: WireValue) -> Result<RemoteAction, CommandError> {
    let spec = spec(name).ok_or_else(|| CommandError::Unknown(name.to_owned()))?;
    let n = spec.name;
    let bad = |got: &WireValue| CommandError::BadValue {
        command: n,
        expected: spec.value.name(),
        got: describe(got),
    };
    if spec.value == ValueKind::None {
        if value != WireValue::None {
            return Err(CommandError::UnexpectedValue(n));
        }
    } else if value == WireValue::None {
        return Err(CommandError::MissingValue {
            command: n,
            expected: spec.value.name(),
        });
    }
    use Action as A;
    use RemoteAction::Core;
    Ok(match n {
        "next" => Core(A::QueueNext),
        "prev" => Core(A::QueuePrev),
        "show" => Core(A::LiveSet(true)),
        "hide" => Core(A::LiveSet(false)),
        "on_air" => Core(A::LiveSet(coerce_bool(&value).ok_or_else(|| bad(&value))?)),
        "theme" => RemoteAction::ThemeSet(coerce_text(&value).ok_or_else(|| bad(&value))?),
        "opacity" => RemoteAction::OutputFade(coerce_unit(&value).ok_or_else(|| bad(&value))?),
        "confidence" => RemoteAction::DetectThreshold(
            coerce_unit(&value)
                .ok_or_else(|| bad(&value))?
                .clamp(0.5, 1.0),
        ),
        "send_to_live" => Core(A::PresentPreview),
        "bible_next" => Core(A::VerseNext),
        "bible_prev" => Core(A::VersePrev),
        "add_to_queue" => Core(A::QueueAdd),
        "auto_broadcast" => Core(A::AutoToggle),
        "set_auto_broadcast" => Core(A::AutoSet(coerce_bool(&value).ok_or_else(|| bad(&value))?)),
        "black" => Core(A::Black),
        "clear" => Core(A::Clear),
        "present_detection" => {
            RemoteAction::PresentDetection(coerce_index(&value).ok_or_else(|| bad(&value))?)
        }
        "follow" => Core(A::FollowToggle),
        "set_follow" => Core(A::FollowSet(
            coerce_bool(&value).ok_or_else(|| bad(&value))?,
        )),
        "translation" => {
            let t = coerce_text(&value).ok_or_else(|| bad(&value))?;
            Core(A::TranslationSet(
                TranslationCode::new(&t).map_err(|_| bad(&value))?,
            ))
        }
        _ => return Err(CommandError::Unknown(name.to_owned())),
    })
}

fn describe(v: &WireValue) -> String {
    match v {
        WireValue::None => "nothing".into(),
        WireValue::Bool(b) => format!("bool {b}"),
        WireValue::Int(i) => format!("int {i}"),
        WireValue::Float(f) => format!("float {f}"),
        WireValue::Str(s) => format!("string {:?}", s.chars().take(40).collect::<String>()),
        WireValue::Unsupported(t) => t.clone(),
    }
}

/// Bool from Bool, Int 0/1, Float ≥ 0.5, strings `true/1/on`, `false/0/off`.
pub fn coerce_bool(v: &WireValue) -> Option<bool> {
    match v {
        WireValue::Bool(b) => Some(*b),
        WireValue::Int(0) => Some(false),
        WireValue::Int(1) => Some(true),
        WireValue::Float(f) if f.is_finite() => Some(*f >= 0.5),
        WireValue::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "on" => Some(true),
            "false" | "0" | "off" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// Normalised float: floats clamped to 0–1; ints > 1 are percent.
pub fn coerce_unit(v: &WireValue) -> Option<f32> {
    let f = match v {
        WireValue::Float(f) if f.is_finite() => *f,
        WireValue::Int(i) if *i > 1 => *i as f64 / 100.0,
        WireValue::Int(i) => *i as f64,
        _ => return None,
    };
    Some(f.clamp(0.0, 1.0) as f32)
}

/// Integer 1–9 (an integral float is accepted, as many OSC controllers only send floats).
pub fn coerce_index(v: &WireValue) -> Option<u8> {
    let i = match v {
        WireValue::Int(i) => *i,
        WireValue::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 100.0 => *f as i64,
        WireValue::Str(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    u8::try_from(i).ok().filter(|n| (1..=9).contains(n))
}

/// Non-empty trimmed text of at most 200 characters; numbers are accepted as text (OSC).
pub fn coerce_text(v: &WireValue) -> Option<String> {
    let s = match v {
        WireValue::Str(s) => s.trim().to_owned(),
        WireValue::Int(i) => i.to_string(),
        WireValue::Float(f) if f.is_finite() => f.to_string(),
        _ => return None,
    };
    (!s.is_empty() && s.chars().count() <= MAX_TEXT && !s.chars().any(char::is_control))
        .then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_names_are_unique_and_the_original_twelve_are_first() {
        let names: Vec<_> = WIRE_COMMANDS.iter().map(|s| s.name).collect();
        let mut dedup = names.clone();
        dedup.sort_unstable();
        dedup.dedup();
        assert_eq!(dedup.len(), names.len());
        assert_eq!(
            names.get(..12).unwrap(),
            [
                "next",
                "prev",
                "show",
                "hide",
                "on_air",
                "theme",
                "opacity",
                "confidence",
                "send_to_live",
                "bible_next",
                "bible_prev",
                "add_to_queue"
            ]
        );
        assert_eq!(names.len(), 20);
    }

    #[test]
    fn coercions_match_the_tauri_app() {
        assert_eq!(coerce_bool(&WireValue::Float(0.7)), Some(true));
        assert_eq!(coerce_bool(&WireValue::Float(0.2)), Some(false));
        assert_eq!(coerce_bool(&WireValue::Int(42)), None);
        assert_eq!(coerce_bool(&WireValue::Str("ON".into())), Some(true));
        assert_eq!(coerce_bool(&WireValue::Str("off".into())), Some(false));
        assert_eq!(coerce_bool(&WireValue::Str("maybe".into())), None);
        assert_eq!(coerce_unit(&WireValue::Int(75)), Some(0.75));
        assert_eq!(coerce_unit(&WireValue::Int(1)), Some(1.0));
        assert_eq!(coerce_unit(&WireValue::Int(-3)), Some(0.0));
        assert_eq!(coerce_unit(&WireValue::Int(250)), Some(1.0));
        assert_eq!(coerce_unit(&WireValue::Float(1.7)), Some(1.0));
        assert_eq!(coerce_unit(&WireValue::Float(f64::NAN)), None);
        assert_eq!(coerce_unit(&WireValue::Str("0.5".into())), None);
        assert_eq!(coerce_index(&WireValue::Float(3.0)), Some(3));
        assert_eq!(coerce_index(&WireValue::Int(0)), None);
        assert_eq!(coerce_index(&WireValue::Int(10)), None);
    }

    #[test]
    fn confidence_is_clamped_to_the_threshold_domain() {
        assert_eq!(
            parse_command("confidence", WireValue::Float(0.2)),
            Ok(RemoteAction::DetectThreshold(0.5))
        );
        assert_eq!(
            parse_command("confidence", WireValue::Int(90)),
            Ok(RemoteAction::DetectThreshold(0.9))
        );
    }

    #[test]
    fn value_rules() {
        assert_eq!(
            parse_command("next", WireValue::Int(1)),
            Err(CommandError::UnexpectedValue("next"))
        );
        assert!(matches!(
            parse_command("on_air", WireValue::None),
            Err(CommandError::MissingValue { .. })
        ));
        assert!(matches!(
            parse_command("translation", WireValue::Str("not a code".into())),
            Err(CommandError::BadValue { .. })
        ));
        assert!(matches!(
            parse_command("nope", WireValue::None),
            Err(CommandError::Unknown(_))
        ));
    }
}
