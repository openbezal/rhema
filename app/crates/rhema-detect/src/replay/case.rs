//! The replay file format and loading a case from disk.

use super::*;

pub const FORMAT: &str = "rhema-replay/1";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MetaSettings {
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub follow: bool,
    #[serde(default = "yes")]
    pub follow_reading: bool,
    #[serde(default)]
    pub embeddings: bool,
    #[serde(default)]
    pub voice_translation: bool,
}

pub(super) fn yes() -> bool {
    true
}

/// `meta.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub format: String,
    pub name: String,
    #[serde(default = "en")]
    pub language: String,
    pub primary_translation: String,
    #[serde(default)]
    pub installed: Vec<String>,
    #[serde(default)]
    pub settings: MetaSettings,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub duration_ms: u64,
}

pub(super) fn en() -> String {
    "en".to_owned()
}

/// One `events.jsonl` line; `t_ms` is monotonic from session start.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Partial {
        t_ms: u64,
        utt: u64,
        #[serde(default)]
        seq: u32,
        text: String,
    },
    Final {
        t_ms: u64,
        utt: u64,
        text: String,
    },
    Operator {
        t_ms: u64,
        action: String,
        #[serde(default, rename = "ref")]
        reference: Option<String>,
        #[serde(default)]
        translation: Option<String>,
        #[serde(default)]
        value: Option<bool>,
    },
}

impl Event {
    pub fn t_ms(&self) -> u64 {
        match self {
            Event::Partial { t_ms, .. }
            | Event::Final { t_ms, .. }
            | Event::Operator { t_ms, .. } => *t_ms,
        }
    }
}

/// A reference pattern in `must_not`: a full reference or `{ "book": "OBA", "chapter": 1 }`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Pattern {
    Ref(String),
    Book {
        book: String,
        #[serde(default)]
        chapter: Option<u16>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Max {
    pub max: usize,
}

/// One `expect.jsonl` line. Exactly one selector (`after`, `by_ms`, `at_end`, `window_ms`) plus
/// any checks. Unknown keys are an error: a misspelt check would otherwise check nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    /// "utt:N": events produced while processing utterance N (its partials and final).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// Events produced up to this time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_end: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_ms: Option<[u64; 2]>,
    /// "direct" (default) or "paraphrase".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub must: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub must_not: Vec<Pattern>,
    /// The list is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub none: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    /// Top paraphrase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<String>,
    /// Reason of the top paraphrase: exact_verse, phrase, key_terms, passage_being_read, introduced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Reading position (after the utterance, or at the end).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
    /// Live passage (after the utterance, or at the end); "clear" for nothing on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_changes: Option<Max>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withdrawn: Vec<String>,
    /// Reading advances expected (in order).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advances: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged: Option<String>,
    /// Expected translation switch code; "" for no switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_max: Option<usize>,
    /// Largest reading buffer seen during the replay, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_max: Option<usize>,
}

#[derive(Debug, thiserror::Error)]
pub enum ReplayError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("{path}:{line}: {source}")]
    Json {
        path: String,
        line: usize,
        source: serde_json::Error,
    },
    #[error("{0}")]
    Invalid(String),
}

/// A loaded replay case.
#[derive(Clone, Debug)]
pub struct Case {
    pub meta: Meta,
    pub events: Vec<Event>,
    pub expect: Vec<Expect>,
}

pub(super) fn read(path: &Path) -> Result<String, ReplayError> {
    std::fs::read_to_string(path).map_err(|source| ReplayError::Io {
        path: path.display().to_string(),
        source,
    })
}

pub(super) fn jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>, ReplayError> {
    let text = read(path)?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        out.push(
            serde_json::from_str(line).map_err(|source| ReplayError::Json {
                path: path.display().to_string(),
                line: i + 1,
                source,
            })?,
        );
    }
    Ok(out)
}

impl Case {
    pub fn load(dir: &Path) -> Result<Self, ReplayError> {
        let meta_path = dir.join("meta.json");
        let meta: Meta =
            serde_json::from_str(&read(&meta_path)?).map_err(|source| ReplayError::Json {
                path: meta_path.display().to_string(),
                line: 0,
                source,
            })?;
        if meta.format != FORMAT {
            return Err(ReplayError::Invalid(format!(
                "{}: unknown format {:?}",
                dir.display(),
                meta.format
            )));
        }
        let events = jsonl(&dir.join("events.jsonl"))?;
        let expect_path = dir.join("expect.jsonl");
        let expect = if expect_path.exists() {
            jsonl(&expect_path)?
        } else {
            Vec::new()
        };
        let case = Self {
            meta,
            events,
            expect,
        };
        case.validate()?;
        Ok(case)
    }

    /// Translation codes are valid and every operator event is one the runner acts on.
    pub fn validate(&self) -> Result<(), ReplayError> {
        let bad = |msg: String| ReplayError::Invalid(format!("{}: {msg}", self.meta.name));
        for code in std::iter::once(&self.meta.primary_translation).chain(&self.meta.installed) {
            if TranslationCode::new(code).is_err() {
                return Err(bad(format!("invalid translation code {code:?}")));
            }
        }
        for e in &self.events {
            let Event::Operator {
                t_ms,
                action,
                reference,
                ..
            } = e
            else {
                continue;
            };
            match action.as_str() {
                "present" => {
                    if reference.as_deref().and_then(parse_ref).is_none() {
                        return Err(bad(format!(
                            "operator present at {t_ms} ms has no valid ref ({reference:?})"
                        )));
                    }
                }
                "clear" | "new_session" | "auto" | "follow" => {}
                other => {
                    return Err(bad(format!(
                        "unknown operator action {other:?} at {t_ms} ms"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// Parse "JHN 3:16", "ROM 8:28-30" (USFM book code, `C:V[-E]`).
pub fn parse_ref(s: &str) -> Option<Passage> {
    let (code, rest) = s.trim().split_once(' ')?;
    let book = canon::book_by_usfm(code)?.number;
    let (c, v) = rest.split_once(':')?;
    let chapter: u16 = c.parse().ok()?;
    let (start, end) = match v.split_once(['-', '–']) {
        Some((a, b)) => (a.parse().ok()?, b.parse().ok()?),
        None => {
            let a: u16 = v.parse().ok()?;
            (a, a)
        }
    };
    let first = PassageRef::new(book, chapter, start)?;
    Passage::range(first, end)
}

/// Format a passage as a USFM reference.
pub fn fmt_ref(p: &Passage) -> String {
    let code = canon::book(p.book).map_or("???", |b| b.usfm);
    if p.start == p.end {
        format!("{code} {}:{}", p.chapter, p.start)
    } else {
        format!("{code} {}:{}-{}", p.chapter, p.start, p.end)
    }
}

pub(super) fn fmt_pos(r: &PassageRef) -> String {
    fmt_ref(&Passage::verse(*r))
}
