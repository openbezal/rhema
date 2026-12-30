//! Every listening message the operator can see. Technical detail goes to the log instead.

use rhema_audio::{AudioNotice, CaptureError, OpenError, SwitchReason};
use rhema_detect::Reason;
use rhema_stt::SttFailure;

pub const NO_KEY: &str = "Add a Deepgram key to start listening.";
pub const NO_MIC: &str = "No microphone found. Plug one in to start listening.";
pub const MIC_ENDED: &str = "The microphone stopped working. Check it, then press Retry.";
pub const ENDED: &str = "Transcription stopped unexpectedly. Press Retry.";
pub const OFFLINE: &str = "No connection to Deepgram. Trying again every 10 seconds.";

pub const TEST_ENDED: &str = "The microphone stopped working. Check it and test again.";

/// The same trouble, seen from the microphone test in Settings, which has no Retry.
pub fn test_error(e: &CaptureError) -> String {
    match e {
        CaptureError::NoInputDevice => "No microphone found. Plug one in and test again.".into(),
        CaptureError::DeviceUnavailable { .. } => capture_error(e),
        _ => "The microphone could not be opened. Test again.".into(),
    }
}

/// What Deepgram said about the key when it was checked (STT-34).
pub fn key_check(f: &SttFailure) -> String {
    match f {
        SttFailure::KeyRejected => "Deepgram does not accept this key.",
        SttFailure::NoCredit => "The key is right, but the Deepgram account has no credit left.",
        SttFailure::DnsFailed | SttFailure::Network(_) | SttFailure::ConnectTimeout => {
            "Deepgram could not be reached. Check the internet connection."
        }
        SttFailure::ServerError(_) => "Deepgram is having problems. Try again in a moment.",
        f => return failure(f),
    }
    .into()
}

pub fn capture_error(e: &CaptureError) -> String {
    match e {
        CaptureError::NoInputDevice => NO_MIC.into(),
        CaptureError::DeviceUnavailable { device, reason, .. } => match reason {
            OpenError::Missing => format!("{device} is not connected."),
            OpenError::Busy => format!("{device} is being used by another app."),
            OpenError::Unsupported(_) | OpenError::Failed(_) => format!("{device} could not be opened."),
        },
        CaptureError::List(_) => "The list of microphones could not be read. Press Retry.".into(),
        CaptureError::AlreadyRunning | CaptureError::Spawn(_) | CaptureError::StopTimeout(_) => {
            "The microphone could not be started. Press Retry.".into()
        }
    }
}

pub fn failure(f: &SttFailure) -> String {
    match f {
        SttFailure::NoApiKey => NO_KEY,
        SttFailure::KeyRejected => "Deepgram did not accept the key. Check it and try again.",
        SttFailure::NoCredit => "The Deepgram account has no credit left.",
        SttFailure::BadRequest(_) => "Deepgram refused to start transcribing.",
        SttFailure::DnsFailed | SttFailure::Network(_) => "No internet connection. Check the network, then press Retry.",
        SttFailure::ConnectTimeout => "Deepgram did not answer. Check the network, then press Retry.",
        SttFailure::TlsFailed(_) => "A secure connection to Deepgram was not possible on this network.",
        SttFailure::ProxyFailed(_) => "The network's proxy did not let Rhema reach Deepgram.",
        SttFailure::ServerError(_) => "Deepgram is having problems. Wait a moment, then press Retry.",
        SttFailure::NoInputDevice => NO_MIC,
        SttFailure::DeviceOpenFailed { device, .. } => return format!("{device} could not be opened."),
        SttFailure::Internal(_) => ENDED,
    }
    .into()
}

pub fn notice(n: &AudioNotice) -> String {
    match n {
        AudioNotice::SendingSilence { device } => {
            format!("Rhema is getting silence from {device}. Check that it is on and that Rhema may use the microphone.")
        }
        AudioNotice::TooQuiet { device } => format!("{device} is very quiet. Check the mic or turn it up."),
        AudioNotice::FallingBehind { .. } => "This computer is too busy: some words may be missed.".into(),
        AudioNotice::Switched { from, to, reason } => {
            let why = match reason {
                SwitchReason::Missing => "is not connected",
                SwitchReason::Busy => "is being used by another app",
                SwitchReason::Lost => "stopped working",
            };
            format!("{from} {why}. Listening on {to}.")
        }
        AudioNotice::Returned { device } => format!("{device} is back."),
        AudioNotice::NameMatched { device } => format!("Listening on {device}, matched by its name."),
    }
}

pub fn mic_lost(device: &str) -> String {
    format!("{device} stopped working. Looking for a microphone…")
}

pub fn not_installed(translation: &str) -> String {
    format!("{translation} is not installed")
}

/// Why a paraphrase card is shown.
pub fn reason(r: Reason) -> String {
    match r {
        Reason::ExactVerse => "The whole verse was said".into(),
        Reason::Phrase { n } => format!("{n} words in a row match"),
        Reason::KeyTerms { n } => format!("{n} key words match"),
        Reason::PassageBeingRead => "In the chapter being read".into(),
        Reason::Introduced => "Introduced as scripture".into(),
    }
}
