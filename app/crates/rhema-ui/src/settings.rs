//! Settings: what the screen holds, and the changes it makes. Every change applies at once and is
//! saved by itself. The desk never reads a file or a secret; it asks the services through
//! [`data::ask`] and is told what they found.

use rhema_core::feeds::ParaphraseLimits;
use rhema_core::{CardKind, Input, Preferences, canon};
use rune::{Key, KeyEvent, SecretInput, TextEdit, Tx};

use crate::data::{self, DataRequest, Secret};
use crate::listening::Meter;
use crate::{AppState, apply, freeze};

/// Paraphrases kept, and for how many seconds (UI-59).
pub const KEPT: (usize, usize) = (1, 100);
pub const KEPT_SECS: (u64, u64) = (1, 300);
/// Microphone volume, in dB.
pub const GAIN: (i16, i16) = (-20, 20);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Listening,
    Verses,
    Books,
    Hymnals,
    Remote,
    Data,
    Shortcuts,
    About,
}

impl Section {
    pub const ALL: [Section; 8] = [
        Section::Listening,
        Section::Verses,
        Section::Books,
        Section::Hymnals,
        Section::Remote,
        Section::Data,
        Section::Shortcuts,
        Section::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Listening => "Listening",
            Section::Verses => "Verses",
            Section::Books => "Book names",
            Section::Hymnals => "Bibles and hymnals",
            Section::Remote => "Remote control",
            Section::Data => "Saved data",
            Section::Shortcuts => "Shortcuts",
            Section::About => "About",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Section::Listening => "listening",
            Section::Verses => "verses",
            Section::Books => "books",
            Section::Hymnals => "hymnals",
            Section::Remote => "remote",
            Section::Data => "data",
            Section::Shortcuts => "shortcuts",
            Section::About => "about",
        }
    }
}

/// Which channel of a microphone is listened to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Channel {
    /// Whichever one has the sound.
    #[default]
    Auto,
    Left,
    Right,
    Both,
}

/// A microphone the operator chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicChoice {
    /// Names the device for the audio service; empty when only its name was saved.
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicOptions {
    /// `None` follows the computer's own choice.
    pub device: Option<MicChoice>,
    /// Use another microphone when this one fails.
    pub auto_switch: bool,
    pub channel: Channel,
    /// Tenths of a dB.
    pub gain: i16,
    /// The language being spoken: a code from [`LANGUAGES`].
    pub language: &'static str,
}

/// What can be written down as it is spoken: Deepgram's code and the name shown. Deepgram has no
/// Igbo (it refuses `ig`); `multi` covers European and Asian languages but no West African one.
pub const LANGUAGES: [(&str, &str); 13] = [
    ("en", "English"),
    ("yo", "Yoruba"),
    ("ha", "Hausa"),
    ("ak", "Akan (Twi)"),
    ("sw", "Swahili"),
    ("am", "Amharic"),
    ("zu", "Zulu"),
    ("af", "Afrikaans"),
    ("fr", "French"),
    ("pt", "Portuguese"),
    ("es", "Spanish"),
    ("de", "German"),
    ("multi", "English mixed with French, Spanish or others"),
];

/// The listed language with this code; English when a saved one is not known.
pub fn language(code: &str) -> (&'static str, &'static str) {
    LANGUAGES.into_iter().find(|(c, _)| *c == code).unwrap_or(LANGUAGES[0])
}

impl Default for MicOptions {
    fn default() -> Self {
        Self {
            device: None,
            auto_switch: true,
            channel: Channel::Auto,
            gain: 0,
            language: LANGUAGES[0].0,
        }
    }
}

/// Everything saved that `Core` does not hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub one_click_live: bool,
    pub mic: MicOptions,
}

/// A connected microphone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicInfo {
    pub id: String,
    pub name: String,
    pub channels: u16,
    /// The computer's own choice.
    pub is_default: bool,
}

/// What the services know about the Deepgram key. The key itself never comes back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum KeyState {
    /// Not looked up yet.
    #[default]
    Unknown,
    Missing,
    /// In this computer's password store.
    Saved,
    /// From `DEEPGRAM_API_KEY`, which wins over a saved one (STT-33).
    FromEnvironment,
    /// The password store refused it: gone when Rhema closes.
    ThisTimeOnly,
    /// The password store could not be read.
    Unreadable,
}

impl KeyState {
    pub fn is_set(&self) -> bool {
        matches!(
            self,
            KeyState::Saved | KeyState::FromEnvironment | KeyState::ThisTimeOnly
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyRequest {
    Look,
    Save(Secret),
    Remove,
    Check,
}

/// The answer to "Check key" (STT-34).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum KeyCheck {
    #[default]
    None,
    Asking,
    Good,
    Bad(String),
}

/// What the key card shows instead of the key's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyMode {
    #[default]
    Shown,
    Typing,
    /// "Remove the saved key?"
    Removing,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MicTest {
    #[default]
    Off,
    Opening,
    /// The level is live, on the microphone named here.
    On(String),
    /// It did not open, or stopped by itself.
    Failed(String),
}

/// A number being typed.
#[derive(Debug)]
pub struct Typing {
    pub id: &'static str,
    pub edit: TextEdit,
}

#[derive(Default)]
pub struct SettingsUi {
    /// The section on screen; `None` when Settings is closed.
    pub open: Option<Section>,
    /// The section to come back to.
    pub last: Section,
    /// The list of languages is open.
    pub languages_open: bool,
    pub key: KeyState,
    pub key_mode: KeyMode,
    pub key_check: KeyCheck,
    pub key_edit: SecretInput,
    /// `None` until they have been listed.
    pub mics: Option<Result<Vec<MicInfo>, String>>,
    pub test: MicTest,
    /// Counts tests, so news about an earlier one is ignored.
    pub test_id: u64,
    pub meter: Meter,
    /// Something wrong with the microphone being tested: silence, or very quiet.
    pub test_note: Option<String>,
    /// "Let other devices control the screen?" is waiting for an answer.
    pub ask_network: bool,
    pub show_code: bool,
    pub typing: Option<Typing>,
    /// The licence on screen in About.
    pub licence: usize,
}

impl SettingsUi {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

// ---- getting around -------------------------------------------------------------------------

pub fn open(s: &mut AppState, section: Section) {
    commit(s);
    if !s.ui.settings.is_open() {
        // Both detection lists are off screen from now on, so nothing would report leaving them.
        for k in [CardKind::Direct, CardKind::Paraphrase] {
            freeze::note(s, k, |a| *a = freeze::Attention::default());
        }
        s.ui.hovered = None;
        s.ui.picker_open = false;
        s.ui.help_open = false;
        data::ask(s, DataRequest::Key(KeyRequest::Look));
    }
    if section != Section::Listening {
        test(s, false);
    } else {
        data::ask(s, DataRequest::Microphones);
    }
    let ui = &mut s.ui.settings;
    ui.open = Some(section);
    ui.last = section;
    ui.show_code = false;
    stop_typing(s);
}

pub fn close(s: &mut AppState) {
    commit(s);
    test(s, false);
    stop_typing(s);
    s.ui.settings.open = None;
    s.ui.settings.languages_open = false;
    s.ui.settings.ask_network = false;
    s.ui.settings.show_code = false;
}

fn stop_typing(s: &mut AppState) {
    let ui = &mut s.ui.settings;
    ui.typing = None;
    ui.key_mode = KeyMode::Shown;
    ui.key_edit.clear_and_hide();
}

/// Keys while Settings is open. `Some(consumed)` when this screen has dealt with the key; `None`
/// leaves it to the desk. Only LIVE, Black and Clear get through, and only when nothing is being
/// typed: arrows, Enter, Space, digits and Escape must never change what is on air from here.
pub(crate) fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    if s.ui.confirm.is_some() || s.ui.data.dialog().is_some() || s.ui.help_open {
        return None;
    }
    if s.ui.settings.ask_network && !matches!(ev.key, Key::Escape) {
        return Some(false);
    }
    match &ev.key {
        // The desk's own chord would focus a field that isn't on screen.
        Key::Command('k') => Some(true),
        Key::Command(_) => Some(false),
        Key::Escape => {
            if !tx.key_repeat() {
                escape(s, tx);
            }
            Some(true)
        }
        _ if tx.text_focused() => Some(false),
        Key::Text(t)
            if !ev.mods.shift && matches!(t.as_str(), "l" | "L" | "b" | "B" | "c" | "C") =>
        {
            None
        }
        _ => Some(false),
    }
}

/// Escape, one layer at a time; it never reaches the outputs from here.
fn escape(s: &mut AppState, tx: &mut Tx) {
    let ui = &mut s.ui.settings;
    if std::mem::take(&mut ui.languages_open) || std::mem::take(&mut ui.ask_network) {
        return;
    }
    if ui.typing.take().is_some() || ui.key_mode != KeyMode::Shown || tx.text_focused() {
        stop_typing(s);
        tx.blur();
        return;
    }
    close(s);
}

// ---- changes --------------------------------------------------------------------------------

/// What the desk holds now, as it is saved.
pub fn options(s: &AppState) -> Options {
    Options {
        one_click_live: s.ui.one_click_live,
        mic: s.ui.mic.clone(),
    }
}

fn changed(s: &mut AppState) {
    let options = options(s);
    data::ask(
        s,
        DataRequest::Options {
            options,
            save: true,
        },
    );
    // The services save what they are told after an input.
    apply(s, Input::Tick);
}

/// Saved options, at launch or after an import or reset.
pub(crate) fn loaded(s: &mut AppState, o: Options) {
    s.ui.one_click_live = o.one_click_live;
    s.ui.mic = o.mic.clone();
    data::ask(
        s,
        DataRequest::Options {
            options: o,
            save: false,
        },
    );
}

pub fn set_one_click(s: &mut AppState, on: bool) {
    s.ui.one_click_live = on;
    changed(s);
}

pub fn set_mic(s: &mut AppState, f: impl FnOnce(&mut MicOptions)) {
    let before = s.ui.mic.clone();
    f(&mut s.ui.mic);
    if s.ui.mic == before {
        return;
    }
    changed(s);
    // Another microphone, or another way of picking one, is a test of that one from here on.
    let moved = (&before.device, before.auto_switch) != (&s.ui.mic.device, s.ui.mic.auto_switch);
    if moved && matches!(s.ui.settings.test, MicTest::Opening | MicTest::On(_)) {
        test(s, true);
    }
}

pub fn set_limits(s: &mut AppState, l: ParaphraseLimits) {
    let l = ParaphraseLimits {
        capacity: l.capacity.clamp(KEPT.0, KEPT.1),
        retain_ms: l.retain_ms.clamp(KEPT_SECS.0 * 1000, KEPT_SECS.1 * 1000),
    };
    if l != s.core.feeds.limits {
        apply(
            s,
            Input::PreferencesLoaded(Preferences {
                limits: Some(l),
                ..Preferences::default()
            }),
        );
        // Lets the lists shorten now rather than at the next tick.
        apply(s, Input::Tick);
    }
}

/// The longest name a book can be given.
const BOOK_NAME: usize = 40;

/// Calls a book `name` on screen and on the desk. An empty name gives it its own back.
pub fn rename_book(s: &mut AppState, book: u8, name: &str) {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name.chars().filter(|c| !c.is_control()).take(BOOK_NAME).collect();
    let mut names = (*s.core.book_names).clone();
    if name.is_empty() || canon::book(book).is_none_or(|b| b.english == name) {
        names.remove(&book);
    } else {
        names.insert(book, name.trim_end().into());
    }
    if names != *s.core.book_names {
        apply(s, Input::PreferencesLoaded(Preferences { book_names: Some(names.into()), ..Preferences::default() }));
    }
}

// ---- microphone test ------------------------------------------------------------------------

/// Whether listening has the microphone, so it cannot be tested.
pub fn listening(s: &AppState) -> bool {
    s.core.listening || s.core.run.is_some() || s.listening.bar.is_running()
}

pub fn test(s: &mut AppState, on: bool) {
    let ui = &mut s.ui.settings;
    if !on && !matches!(ui.test, MicTest::Opening | MicTest::On(_)) {
        ui.test = MicTest::Off;
        ui.test_note = None;
        return;
    }
    ui.test_id += 1;
    ui.test = if on { MicTest::Opening } else { MicTest::Off };
    ui.test_note = None;
    ui.meter.set(0.0);
    data::ask(s, DataRequest::TestMicrophone(on));
}

// ---- the key --------------------------------------------------------------------------------

pub fn type_key(s: &mut AppState, tx: &mut Tx) {
    s.ui.settings.key_mode = KeyMode::Typing;
    s.ui.settings.key_edit.clear_and_hide();
    tx.focus_when_shown(KEY_FIELD, false);
}

pub const KEY_FIELD: &str = "key-field";

pub fn save_key(s: &mut AppState, tx: &mut Tx) {
    let ui = &mut s.ui.settings;
    if ui.key_edit.expose_secret(|k| k.trim().is_empty()) {
        return;
    }
    let key = Secret::new(ui.key_edit.take_secret());
    ui.key_mode = KeyMode::Shown;
    ui.key_check = KeyCheck::None;
    tx.blur();
    data::ask(s, DataRequest::Key(KeyRequest::Save(key)));
}

pub fn remove_key(s: &mut AppState) {
    s.ui.settings.key_mode = KeyMode::Shown;
    s.ui.settings.key_check = KeyCheck::None;
    data::ask(s, DataRequest::Key(KeyRequest::Remove));
}

pub fn check_key(s: &mut AppState) {
    s.ui.settings.key_check = KeyCheck::Asking;
    data::ask(s, DataRequest::Key(KeyRequest::Check));
}

pub(crate) fn key_is(s: &mut AppState, k: KeyState) {
    if !k.is_set() {
        s.ui.settings.key_check = KeyCheck::None;
    }
    s.ui.settings.key = k;
}

pub(crate) fn key_checked(s: &mut AppState, r: Result<(), String>) {
    // An answer about a key that has since been changed says nothing about this one.
    if s.ui.settings.key_check == KeyCheck::Asking {
        s.ui.settings.key_check = r.map_or_else(KeyCheck::Bad, |()| KeyCheck::Good);
    }
}

// ---- typed numbers --------------------------------------------------------------------------

/// A number that can be typed, by the key of its box.
pub fn begin_typing(s: &mut AppState, id: &'static str, value: &str) {
    commit(s);
    let mut edit = TextEdit::new(value.to_owned());
    edit.set_selection(0, edit.text.len());
    s.ui.settings.typing = Some(Typing { id, edit });
}

/// Applies what is being typed. Text that isn't a value is dropped.
pub fn commit(s: &mut AppState) {
    let Some(t) = s.ui.settings.typing.take() else {
        return;
    };
    if t.id == OSC_FROM_ID {
        return set_osc_from(s, &t.edit.text);
    }
    if let Some(b) = canon::BOOKS.iter().find(|b| b.usfm == t.id) {
        return rename_book(s, b.number, &t.edit.text);
    }
    let clean: String = t
        .edit
        .text
        .replace(',', ".")
        .chars()
        .filter(|c| c.is_ascii_digit() || ".-".contains(*c))
        .collect();
    if let Ok(v) = clean.parse::<f32>() {
        set_number(s, t.id, v);
    }
}

pub const GAIN_ID: &str = "mic-gain";
pub const THRESHOLD_ID: &str = "threshold";
pub const KEPT_ID: &str = "kept";
pub const KEPT_SECS_ID: &str = "kept-secs";
pub const HTTP_PORT_ID: &str = "http-port";
pub const OSC_PORT_ID: &str = "osc-port";

pub const OSC_FROM_ID: &str = "osc-from";

/// Sets a number by name, in the units it is shown in.
pub fn set_number(s: &mut AppState, id: &str, v: f32) {
    match id {
        GAIN_ID => {
            let v = v.clamp(f32::from(GAIN.0), f32::from(GAIN.1));
            set_mic(s, |m| m.gain = (v * 10.0).round() as i16);
        }
        THRESHOLD_ID => {
            let v = (v.clamp(50.0, 100.0) * 10.0).round() as u16;
            if v != s.core.detect_threshold {
                crate::dispatch(
                    s,
                    rhema_core::Action::DetectThreshold(v),
                    rhema_core::OperatorVia::Ui,
                );
            }
        }
        KEPT_ID => {
            let l = ParaphraseLimits {
                capacity: v.max(0.0).round() as usize,
                ..s.core.feeds.limits
            };
            set_limits(s, l);
        }
        KEPT_SECS_ID => {
            let l = ParaphraseLimits {
                retain_ms: v.max(0.0).round() as u64 * 1000,
                ..s.core.feeds.limits
            };
            set_limits(s, l);
        }
        HTTP_PORT_ID | OSC_PORT_ID => set_port(s, id == HTTP_PORT_ID, v),
        _ => {}
    }
}

fn set_port(s: &mut AppState, http: bool, v: f32) {
    let port = v.round();
    // Ports below 1024 belong to the system.
    if !(1024.0..=65535.0).contains(&port) {
        s.toast("Use a port from 1024 to 65535");
        return;
    }
    let mut r = s.ui.data.remote.clone();
    let slot = if http {
        &mut r.http_port
    } else {
        &mut r.osc_port
    };
    if *slot != port as u16 {
        *slot = port as u16;
        data::set_remote(s, r);
    }
}

/// The devices OSC is taken from, separated by commas or spaces. Nothing changes if one is wrong:
/// a list that quietly lost an address would let in fewer devices than it says.
fn set_osc_from(s: &mut AppState, typed: &str) {
    let parts = typed.split([',', ' ', ';']).filter(|p| !p.is_empty());
    let list: Result<Vec<_>, _> = parts
        .map(|p| p.parse::<std::net::IpAddr>().map_err(|_| p.to_owned()))
        .collect();
    match list {
        Ok(osc_from) if osc_from != s.ui.data.remote.osc_from => {
            data::set_remote(
                s,
                data::RemoteSettings {
                    osc_from,
                    ..s.ui.data.remote.clone()
                },
            );
        }
        Ok(_) => {}
        Err(bad) => s.toast(format!("{bad} is not a device address like 192.168.1.20")),
    }
}

/// Turns remote control's reach up or down. Letting other devices in is asked about first.
pub fn reach(s: &mut AppState, other_devices: bool) {
    if other_devices && !s.ui.data.remote.other_devices {
        s.ui.settings.ask_network = true;
    } else {
        set_remote(s, |r| r.other_devices = other_devices);
    }
}

pub fn allow_network(s: &mut AppState) {
    if std::mem::take(&mut s.ui.settings.ask_network) {
        set_remote(s, |r| r.other_devices = true);
    }
}

pub fn set_remote(s: &mut AppState, f: impl FnOnce(&mut data::RemoteSettings)) {
    let mut r = s.ui.data.remote.clone();
    f(&mut r);
    if r != s.ui.data.remote {
        s.ui.settings.show_code = false;
        data::set_remote(s, r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_never_prints() {
        let k = format!(
            "{:?}",
            DataRequest::Key(KeyRequest::Save(Secret::new("dg-123")))
        );
        assert!(!k.contains("dg-123"), "{k}");
    }
}
