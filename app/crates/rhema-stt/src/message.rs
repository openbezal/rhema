//! Deepgram streaming messages (STT-23) and handshake error bodies (STT-26).
//!
//! Times in these messages are seconds from the start of the audio sent on that socket.

use serde::Deserialize;

/// A server → client text message.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type")]
pub enum DgMessage {
    Results(DgResults),
    UtteranceEnd(DgUtteranceEnd),
    SpeechStarted(DgSpeechStarted),
    /// Logged at debug; contents unused.
    Metadata(serde_json::Value),
    /// Sent before Deepgram closes the socket on an error.
    Error(DgError),
    /// Any other `type`: ignored with a debug log.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DgResults {
    /// Seconds from the socket's first audio.
    pub start: f64,
    pub duration: f64,
    #[serde(default)]
    pub is_final: bool,
    #[serde(default)]
    pub speech_final: bool,
    pub channel: DgChannel,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DgChannel {
    #[serde(default)]
    pub alternatives: Vec<DgAlternative>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DgAlternative {
    #[serde(default)]
    pub transcript: String,
    #[serde(default)]
    pub confidence: f64,
    #[serde(default)]
    pub words: Vec<DgWord>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DgWord {
    pub word: String,
    pub start: f64,
    pub end: f64,
    #[serde(default)]
    pub confidence: f64,
    #[serde(default)]
    pub punctuated_word: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DgUtteranceEnd {
    pub last_word_end: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DgSpeechStarted {
    pub timestamp: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct DgError {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub variant: Option<String>,
}

impl DgResults {
    /// The best alternative, if any.
    pub fn best(&self) -> Option<&DgAlternative> {
        self.channel.alternatives.first()
    }
}

/// Parses one text frame. A malformed message is an error for the caller to log and count;
/// it is never fatal (STT-23).
pub fn parse(text: &str) -> Result<DgMessage, serde_json::Error> {
    serde_json::from_str(text)
}

/// Pulls a human-readable reason out of a handshake error body (JSON `err_msg`, `message`,
/// `reason` or `description`, else the trimmed text), capped at 200 characters.
pub fn handshake_reason(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let from_json = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| {
            ["err_msg", "message", "reason", "description"]
                .iter()
                .find_map(|k| v.get(*k).and_then(|m| m.as_str()).map(str::to_owned))
        });
    let reason = from_json.unwrap_or_else(|| text.trim().to_owned());
    let reason: String = reason.chars().take(200).collect();
    if reason.is_empty() {
        "no reason given".to_owned()
    } else {
        reason
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! fixture {
        ($name:literal) => {
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/deepgram/",
                $name
            ))
        };
    }

    #[test]
    fn interim_results() {
        let DgMessage::Results(r) = parse(fixture!("results_interim.json")).unwrap() else {
            panic!()
        };
        assert!(!r.is_final);
        assert!(!r.speech_final);
        assert_eq!(r.start, 4.5);
        let alt = r.best().unwrap();
        assert_eq!(alt.transcript, "turn with me to john");
        assert_eq!(alt.words.len(), 5);
        assert_eq!(alt.words[4].punctuated_word.as_deref(), Some("John"));
    }

    #[test]
    fn final_results() {
        let DgMessage::Results(r) = parse(fixture!("results_final.json")).unwrap() else {
            panic!()
        };
        assert!(r.is_final && r.speech_final);
        let alt = r.best().unwrap();
        assert_eq!(alt.transcript, "Turn with me to John 3:16.");
        assert!((alt.confidence - 0.995).abs() < 0.001);
        assert_eq!(alt.words.last().unwrap().end, 6.82);
    }

    #[test]
    fn empty_results() {
        let DgMessage::Results(r) = parse(fixture!("results_empty.json")).unwrap() else {
            panic!()
        };
        assert_eq!(r.best().unwrap().transcript, "");
    }

    #[test]
    fn vad_and_utterance_events() {
        assert_eq!(
            parse(fixture!("utterance_end.json")).unwrap(),
            DgMessage::UtteranceEnd(DgUtteranceEnd {
                last_word_end: 6.82
            })
        );
        assert_eq!(
            parse(fixture!("speech_started.json")).unwrap(),
            DgMessage::SpeechStarted(DgSpeechStarted { timestamp: 4.48 })
        );
    }

    #[test]
    fn metadata_error_and_unknown() {
        assert!(matches!(
            parse(fixture!("metadata.json")).unwrap(),
            DgMessage::Metadata(_)
        ));
        let DgMessage::Error(e) = parse(fixture!("error.json")).unwrap() else {
            panic!()
        };
        assert_eq!(e.variant.as_deref(), Some("DATA-0000"));
        assert_eq!(
            parse(fixture!("unknown_type.json")).unwrap(),
            DgMessage::Unknown
        );
    }

    #[test]
    fn malformed_is_an_error_not_a_panic() {
        assert!(parse("{not json").is_err());
        assert!(parse(r#"{"no_type": 1}"#).is_err());
        assert!(parse(r#"{"type":"Results","start":"soon"}"#).is_err());
    }

    #[test]
    fn handshake_reasons() {
        assert_eq!(
            handshake_reason(fixture!("handshake_400.json").as_bytes()),
            "Invalid query string: unknown model 'nova-9'."
        );
        assert_eq!(handshake_reason(b"  plain text  "), "plain text");
        assert_eq!(handshake_reason(b""), "no reason given");
        assert_eq!(handshake_reason("x".repeat(500).as_bytes()).len(), 200);
    }
}
